//! GAME-63: inventories and carried counts in saves. An inventory comes back slot for slot, by
//! item name; what a changed catalog or bag has no place for stays in `SavedItems` and in the next
//! save.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use euc_ecs::{Entity, EntityGuid, World, WorldDesc};
use euc_gameplay::harness::wp;
use euc_gameplay::*;
use euc_math::{Rng, StreamId};
use euc_physics::WorldTransform;
use euc_reflect::LocKey;

const PLAYER: EntityGuid = EntityGuid(4);

fn header() -> SaveHeader {
    SaveHeader {
        game_version: "items".into(),
        timestamp_unix_secs: 1_700_000_000,
        playtime_secs: 1.0,
        kind: SaveKind::Manual,
    }
}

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

fn defs() -> Vec<ItemDef> {
    vec![
        item("bolt", 20, 0.05, None),
        item("lamp", 1, 1.5, Some("hand")),
        item("ration", 10, 0.25, None),
    ]
}

fn pack() -> InventoryLayout {
    InventoryLayout {
        name: "pack".into(),
        slots: vec![
            SlotKind::General,
            SlotKind::General,
            SlotKind::General,
            SlotKind::General,
            SlotKind::Equipment("hand".into()),
        ],
        max_weight_kg: Some(25.0),
    }
}

/// A world with a catalog and one persistent player, with an empty bag when `layout` is given.
fn world(defs: Vec<ItemDef>, layout: Option<InventoryLayout>) -> (World, Entity) {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(ItemCatalog::new(defs).unwrap());
    let player = world.spawn();
    world
        .insert(player, WorldTransform::at(wp(1.0, 2.0, 3.0)))
        .unwrap();
    world.assign_guid(player, PLAYER).unwrap();
    world.insert(player, Persistent).unwrap();
    if let Some(layout) = layout {
        world
            .insert(player, Inventory::new(Arc::new(layout)))
            .unwrap();
    }
    (world, player)
}

fn slot(slot: u16, item: &str, count: u32) -> SlotSave {
    SlotSave {
        slot,
        item: item.into(),
        count,
    }
}

fn count(item: &str, count: u32) -> ItemCount {
    ItemCount {
        item: item.into(),
        count,
    }
}

fn record(slots: Vec<SlotSave>, unplaced: Vec<ItemCount>) -> ItemsSave {
    ItemsSave {
        layout: "pack".into(),
        slots,
        unplaced,
    }
}

/// A save of one player with `items` and `carried`, put through a file.
fn save_of(items: Option<ItemsSave>, carried: Option<BTreeMap<String, u32>>) -> SaveGame {
    let codec = SaveCodec::default();
    let game = SaveGame {
        header: header(),
        global: GlobalSave {
            pawns: vec![PawnSave {
                guid: PLAYER,
                transform: WorldTransform::at(wp(1.0, 2.0, 3.0)),
                movement: None,
                respawn: None,
                riding: None,
                items,
                carried,
            }],
            ..GlobalSave::default()
        },
        subsystems: Vec::new(),
        cells: Vec::new(),
    };
    let read = codec.decode(&codec.encode(&game).unwrap()).unwrap();
    assert_eq!(read, game);
    read
}

/// The world's save, put through a file.
fn save(world: &World) -> SaveGame {
    let codec = SaveCodec::default();
    let game = capture_save(world, &[], header()).unwrap();
    let read = codec.decode(&codec.encode(&game).unwrap()).unwrap();
    assert_eq!(read, game);
    read
}

fn load(world: &mut World, game: &SaveGame) -> Restored {
    restore_save(world, game, &[]).unwrap()
}

fn items(game: &SaveGame) -> &ItemsSave {
    game.global.pawns[0].items.as_ref().unwrap()
}

/// A bag's filled slots, by name.
fn bag(world: &World, e: Entity) -> Vec<SlotSave> {
    let catalog = world.resource::<ItemCatalog>().unwrap();
    let inventory = world.get::<Inventory>(e).unwrap();
    (0..inventory.slots().len() as u16)
        .filter_map(|i| {
            let s = inventory.slot(i)?;
            Some(slot(i, &catalog.def(s.item).unwrap().id, s.count))
        })
        .collect()
}

/// How many of each item the entity has, in its bag and in `SavedItems`.
fn totals(world: &World, e: Entity) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    let bag = bag(world, e);
    let kept = world.get::<SavedItems>(e);
    let all = bag
        .iter()
        .map(|s| (s.item.as_str(), s.count))
        .chain(kept.into_iter().flat_map(SavedItems::items));
    for (item, count) in all {
        *out.entry(item.to_string()).or_default() += u64::from(count);
    }
    out
}

fn saved_totals(items: &ItemsSave) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    for (item, count) in SavedItems::Waiting(items.clone()).items() {
        if count > 0 {
            *out.entry(item.to_string()).or_default() += u64::from(count);
        }
    }
    out
}

/// Every rule a transaction keeps: slot kinds, stack limits and the weight capacity.
fn assert_a_transaction_could_have_made_it(world: &World, e: Entity) {
    let catalog = world.resource::<ItemCatalog>().unwrap();
    let inventory = world.get::<Inventory>(e).unwrap();
    let layout = inventory.layout();
    for (kind, stack) in layout.slots.iter().zip(inventory.slots()) {
        let Some(stack) = stack else { continue };
        let def = catalog.def(stack.item).unwrap();
        assert!((1..=def.max_stack).contains(&stack.count));
        if let SlotKind::Equipment(tag) = kind {
            assert_eq!(def.equip.as_ref(), Some(tag));
        }
    }
    if let Some(cap) = layout.max_weight_g() {
        assert!(inventory.weight_g(catalog) <= u64::from(cap));
    }
}

/// A player with gaps, part stacks and an equipped lamp.
fn packed() -> (World, Entity) {
    let (mut w, player) = world(defs(), Some(pack()));
    give(&mut w, player, "lamp", 1).unwrap();
    give(&mut w, player, "bolt", 33).unwrap();
    give(&mut w, player, "ration", 4).unwrap();
    let ops = vec![
        InventoryOp::Equip { from: 0, to: 4 },
        InventoryOp::Consume { slot: 1, count: 13 },
        InventoryOp::Consume { slot: 2, count: 13 },
    ];
    apply_txn(&mut w, player, &InventoryTxn { txn_id: 1, ops }).unwrap();
    assert_eq!(
        bag(&w, player),
        [slot(1, "bolt", 7), slot(3, "ration", 4), slot(4, "lamp", 1)]
    );
    (w, player)
}

#[test]
fn an_inventory_comes_back_slot_for_slot() {
    let (w, player) = packed();
    let game = save(&w);
    assert_eq!(items(&game).layout, "pack");
    assert_eq!(items(&game).slots, bag(&w, player));

    // Into a live player with a starting kit.
    let (mut fresh, e) = world(defs(), Some(pack()));
    give(&mut fresh, e, "bolt", 50).unwrap();
    give(&mut fresh, e, "ration", 9).unwrap();
    let restored = load(&mut fresh, &game);
    assert_eq!((restored.patched, restored.items_left), (1, 0));
    assert_eq!(
        fresh.get::<Inventory>(e).unwrap(),
        w.get::<Inventory>(player).unwrap()
    );
    assert!(fresh.get::<SavedItems>(e).is_none());
    assert_eq!(save(&fresh), game);
}

#[test]
fn items_are_saved_by_name() {
    let (w, player) = packed();
    let mut more = defs();
    more.push(item("anvil", 1, 9.0, None));
    let (mut fresh, e) = world(more, Some(pack()));
    // Control: the new item sorts first, so every index moved.
    let (old, new) = (
        w.resource::<ItemCatalog>().unwrap(),
        fresh.resource::<ItemCatalog>().unwrap(),
    );
    for def in old.defs() {
        assert_ne!(old.id(&def.id), new.id(&def.id));
    }
    load(&mut fresh, &save(&w));
    assert_eq!(bag(&fresh, e), bag(&w, player));
    assert!(fresh.get::<SavedItems>(e).is_none());
}

/// Fills a bag at random, by the calls a game makes.
fn random_packed(rng: &mut Rng) -> (World, Entity) {
    let (mut w, player) = world(defs(), Some(pack()));
    for _ in 0..rng.range_u32(1..6) {
        let name = ["bolt", "lamp", "ration"][rng.range_u32(0..3) as usize];
        give(&mut w, player, name, rng.range_u32(1..30)).unwrap();
        // Moves and drops, some of which are refused.
        let (from, to) = (rng.range_u32(0..5) as u16, rng.range_u32(0..5) as u16);
        let held = w.get::<Inventory>(player).unwrap().slot(from);
        let Some(held) = held else { continue };
        let op = match rng.range_u32(0..3) {
            0 => InventoryOp::Move {
                from,
                to,
                count: held.count,
            },
            1 => InventoryOp::Split {
                from,
                to,
                count: held.count / 2,
            },
            _ => InventoryOp::Consume {
                slot: from,
                count: held.count.div_ceil(3),
            },
        };
        let _ = apply_txn(
            &mut w,
            player,
            &InventoryTxn {
                txn_id: 1,
                ops: vec![op],
            },
        );
    }
    (w, player)
}

const CHANGES: [&str; 7] = [
    "item gone",
    "smaller stack",
    "heavier",
    "other equip",
    "fewer slots",
    "other kinds",
    "lower capacity",
];

fn change(what: &str, defs: &mut Vec<ItemDef>, layout: &mut InventoryLayout, rng: &mut Rng) {
    let i = rng.range_u32(0..defs.len() as u32) as usize;
    match what {
        "item gone" => {
            defs.remove(i);
        }
        "smaller stack" => defs[i].max_stack = 1.max(defs[i].max_stack / 7),
        "heavier" => defs[i].weight_kg = defs[i].weight_kg * 30.0 + 0.01,
        "other equip" => {
            for def in defs {
                def.equip = def.equip.is_none().then(|| "head".into());
            }
        }
        "fewer slots" => {
            layout.slots.remove(rng.range_u32(0..5) as usize);
            layout.slots.truncate(rng.range_u32(1..4) as usize);
        }
        "other kinds" => {
            for kind in &mut layout.slots {
                *kind = match rng.range_u32(0..3) {
                    0 => SlotKind::General,
                    1 => SlotKind::Equipment("hand".into()),
                    _ => SlotKind::Equipment("head".into()),
                };
            }
        }
        "lower capacity" => layout.max_weight_kg = Some(rng.f32() * 3.0),
        other => panic!("{other}"),
    }
}

#[test]
fn nothing_is_lost_when_the_game_changed() {
    let mut rng = Rng::stream(0x5A7E_0063, StreamId(63));
    let mut left_by: BTreeSet<&str> = BTreeSet::new();
    for case in 0..500 {
        // The first seven of ten cases have one cause each, so what they leave is that cause's.
        let mut now = defs();
        let mut layout = pack();
        let only = CHANGES.get(case % 10).copied();
        let (w, _) = if only == Some("other equip") {
            // An item that lost its equipment slot goes to a general one: only a full bag
            // leaves it.
            let (mut w, player) = packed();
            give(&mut w, player, "bolt", 100).unwrap();
            (w, player)
        } else {
            random_packed(&mut rng)
        };
        let game = save(&w);
        let want = saved_totals(items(&game));
        match only {
            Some(what) => change(what, &mut now, &mut layout, &mut rng),
            None => {
                for what in CHANGES {
                    if rng.chance(0.4) {
                        change(what, &mut now, &mut layout, &mut rng);
                    }
                }
            }
        }
        let (mut changed, e) = world(now, Some(layout));
        let restored = load(&mut changed, &game);
        assert_eq!(totals(&changed, e), want, "case {case}");
        assert_a_transaction_could_have_made_it(&changed, e);
        assert_eq!(
            restored.items_left,
            usize::from(changed.get::<SavedItems>(e).is_some())
        );
        if let (Some(what), 1) = (only, restored.items_left) {
            left_by.insert(what);
        }

        // Saved by the changed game, and loaded by the first one again.
        let (mut back, e) = world(defs(), Some(pack()));
        load(&mut back, &save(&changed));
        assert_eq!(totals(&back, e), want, "case {case}, back again");
        assert_a_transaction_could_have_made_it(&back, e);
    }
    assert_eq!(left_by, CHANGES.into_iter().collect());
}

#[test]
fn a_spawned_entity_keeps_its_items_waiting() {
    let (w, player) = packed();
    let game = save(&w);
    let mut empty = World::new(WorldDesc::default());
    let restored = load(&mut empty, &game);
    assert_eq!((restored.spawned, restored.items_left), (1, 1));
    let e = empty.guid_entity(PLAYER).unwrap();
    assert_eq!(items(&save(&empty)), items(&game));

    // No bag, then no catalog: it goes on waiting.
    assert_eq!(
        place_saved_items(&mut empty, e),
        Err(InventoryError::NoInventory)
    );
    empty.insert(e, Inventory::new(Arc::new(pack()))).unwrap();
    assert_eq!(
        place_saved_items(&mut empty, e),
        Err(InventoryError::NoCatalog)
    );
    assert!(empty.get::<SavedItems>(e).is_some());
    empty.insert_resource(ItemCatalog::new(defs()).unwrap());

    // A save between the bag and the call keeps every item too.
    give(&mut empty, e, "bolt", 2).unwrap();
    let between = save(&empty);
    let mut want = saved_totals(items(&game));
    *want.get_mut("bolt").unwrap() += 2;
    assert_eq!(saved_totals(items(&between)), want);

    // The kit it was given goes: the saved bag is the bag.
    assert_eq!(place_saved_items(&mut empty, e), Ok(0));
    assert_eq!(bag(&empty, e), bag(&w, player));
    assert!(empty.get::<SavedItems>(e).is_none());
    assert_eq!(place_saved_items(&mut empty, e), Ok(0));
}

#[test]
fn placing_the_rest_adds_and_does_not_replace() {
    let small = InventoryLayout {
        name: "pouch".into(),
        slots: vec![SlotKind::General],
        max_weight_kg: None,
    };
    let (mut w, player) = world(defs(), Some(small));
    let game = save_of(
        Some(record(
            vec![
                slot(0, "bolt", 20),
                slot(1, "bolt", 5),
                slot(2, "ration", 3),
            ],
            vec![],
        )),
        None,
    );
    assert_eq!(load(&mut w, &game).items_left, 1);
    assert_eq!(bag(&w, player), [slot(0, "bolt", 20)]);
    assert_eq!(
        w.get::<SavedItems>(player),
        Some(&SavedItems::Left(vec![
            count("bolt", 5),
            count("ration", 3)
        ]))
    );
    // There is still no room; then some is made, and a ration is picked up into it.
    assert_eq!(place_saved_items(&mut w, player), Ok(8));
    take(&mut w, player, "bolt", 20).unwrap();
    give(&mut w, player, "ration", 1).unwrap();
    assert_eq!(place_saved_items(&mut w, player), Ok(5));
    assert_eq!(bag(&w, player), [slot(0, "ration", 4)]);
    take(&mut w, player, "ration", 4).unwrap();
    assert_eq!(place_saved_items(&mut w, player), Ok(0));
    assert_eq!(bag(&w, player), [slot(0, "bolt", 5)]);
    assert!(w.get::<SavedItems>(player).is_none());
}

#[test]
fn what_is_left_is_saved_when_the_bag_is_gone() {
    let (mut w, player) = world(defs(), None);
    let left = vec![count("old_coin", 7)];
    w.insert(player, SavedItems::Left(left.clone())).unwrap();
    let game = save(&w);
    assert_eq!(items(&game).unplaced, left);
}

#[test]
fn an_empty_saved_bag_empties_the_live_one() {
    let (w, _) = world(defs(), Some(pack()));
    let game = save(&w);
    let (mut live, e) = packed();
    live.insert(e, SavedItems::Left(vec![count("bolt", 9)]))
        .unwrap();
    assert_eq!(load(&mut live, &game).items_left, 0);
    assert!(bag(&live, e).is_empty());
    assert!(live.get::<SavedItems>(e).is_none());
}

#[test]
fn an_older_save_leaves_the_live_bag_alone() {
    let file = include_bytes!("save_corpus/schema4-format3.msav");
    let game = SaveCodec::default().decode(file).unwrap();
    let (mut live, e) = packed();
    let kept = SavedItems::Left(vec![count("bolt", 9)]);
    let mut carried = Carried::default();
    carried.add("scrap", 3);
    live.insert(e, kept.clone()).unwrap();
    live.insert(e, carried.clone()).unwrap();
    let before = bag(&live, e);
    let restored = load(&mut live, &game);
    assert_eq!((restored.patched, restored.items_left), (1, 1));
    assert_eq!(bag(&live, e), before);
    assert_eq!(live.get::<SavedItems>(e), Some(&kept));
    assert_eq!(live.get::<Carried>(e), Some(&carried));
}

#[test]
fn carried_comes_back_and_keeps_live_limits() {
    let (mut w, player) = world(defs(), None);
    let mut carried = Carried::default();
    carried.add("scrap", 40);
    carried.add("key.red", 1);
    w.insert(player, carried.clone()).unwrap();
    let game = save(&w);

    let (mut live, e) = world(defs(), None);
    let limits: BTreeMap<String, u32> = [("scrap".to_string(), 10)].into();
    live.insert(
        e,
        Carried {
            items: [("scrap".to_string(), 2), ("key.blue".to_string(), 1)].into(),
            limits: limits.clone(),
        },
    )
    .unwrap();
    load(&mut live, &game);
    let back = live.get::<Carried>(e).unwrap();
    assert_eq!((&back.items, &back.limits), (&carried.items, &limits));

    // An entity without one gets one with no limits.
    let mut empty = World::new(WorldDesc::default());
    load(&mut empty, &game);
    let e = empty.guid_entity(PLAYER).unwrap();
    assert_eq!(empty.get::<Carried>(e), Some(&carried));
}

#[test]
fn a_bag_the_catalog_cannot_name_fails_the_save() {
    let (mut w, _) = packed();
    let refused = |w: &World| {
        matches!(
            capture_save(w, &[], header()),
            Err(SaveError::Items(message)) if message.contains("slot 1")
        )
    };
    let full = w.remove_resource::<ItemCatalog>().unwrap();
    assert!(refused(&w));
    w.insert_resource(ItemCatalog::new(Vec::new()).unwrap());
    assert!(refused(&w));
    w.insert_resource(full);
    assert!(capture_save(&w, &[], header()).is_ok());

    // An empty bag needs no catalog.
    let (mut w, _) = world(defs(), Some(pack()));
    w.remove_resource::<ItemCatalog>();
    assert!(capture_save(&w, &[], header()).is_ok());
}

#[test]
fn damaged_records_make_no_items() {
    let huge = u32::MAX;
    for (slots, unplaced) in [
        // A slot twice, a count of 0, a slot past the layout.
        (
            vec![slot(1, "bolt", 5), slot(1, "ration", 6), slot(1, "bolt", 2)],
            vec![],
        ),
        (vec![slot(0, "bolt", 0)], vec![count("lamp", 0)]),
        (vec![slot(5, "bolt", 3), slot(u16::MAX, "lamp", 2)], vec![]),
        // Counts that add past a `u32`, of an item in the catalog and one that is not.
        (
            vec![slot(0, "bolt", huge), slot(1, "bolt", huge)],
            vec![count("bolt", huge), count("gone", huge), count("gone", 9)],
        ),
        (vec![slot(0, "", 1), slot(1, "no such/item", 1)], vec![]),
    ] {
        let saved = record(slots, unplaced);
        let game = save_of(Some(saved.clone()), None);
        let (mut w, e) = world(defs(), Some(pack()));
        load(&mut w, &game);
        assert_eq!(totals(&w, e), saved_totals(&saved), "{saved:?}");
        assert_a_transaction_could_have_made_it(&w, e);
        // And again through the next save.
        assert_eq!(saved_totals(items(&save(&w))), saved_totals(&saved));
    }
}
