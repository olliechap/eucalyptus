//! GAME-17: items, inventories and loot tables.
//!
//! The gate is `random_transactions_conserve_items_and_respect_limits` (gameplay spec, Testing:
//! "Inventory: random txn sequences never duplicate or lose items (conservation), never exceed
//! capacity", 50k cases), over a whole world: the owner's inventory and every pickup in it. The
//! loot gate is `loot_rolls_follow_the_declared_weights` (χ² over 1M rolls).

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_ecs::{Entity, EntityGuid, World, WorldDesc};
use euc_gameplay::harness::wp;
use euc_gameplay::*;
use euc_math::{Rng, StreamId};
use euc_physics::WorldTransform;
use euc_reflect::LocKey;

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

fn catalog() -> ItemCatalog {
    ItemCatalog::new(vec![
        item("bolt", 5, 0.1, None),
        item("lamp", 1, 1.0, Some("hand")),
        ItemDef {
            use_ability: Some("read".into()),
            ..item("note", 20, 0.0, None)
        },
        item("cap", 3, 0.4, Some("head")),
    ])
    .unwrap()
}

fn layout() -> Arc<InventoryLayout> {
    Arc::new(InventoryLayout {
        name: "pack".into(),
        slots: vec![
            SlotKind::General,
            SlotKind::General,
            SlotKind::General,
            SlotKind::General,
            SlotKind::General,
            SlotKind::General,
            SlotKind::Equipment("hand".into()),
            SlotKind::Equipment("head".into()),
        ],
        max_weight_kg: Some(8.0),
    })
}

/// A world with the catalog, an owner with an empty inventory at the origin, and its id.
fn world() -> (World, Entity) {
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(catalog());
    let owner = world.spawn();
    world
        .insert(owner, WorldTransform::at(wp(0.0, 0.0, 0.0)))
        .unwrap();
    world.insert(owner, Interactor::default()).unwrap();
    world.insert(owner, Inventory::new(layout())).unwrap();
    // Reading a note costs one focus (GAME-18): a `Use` is refused once focus runs out.
    let mut effects = EffectLibrary::new();
    effects
        .add(
            GameplayEffect::from_ron(
                r#"(name: "focus_cost", duration: Instant,
                    modifiers: [(attribute: "focus", op: Add, magnitude: -1.0)])"#,
            )
            .unwrap(),
            &TagRegistry::new(),
        )
        .unwrap();
    world.insert_resource(effects);
    install_abilities(
        &mut world,
        vec![AbilityDef::from_ron(r#"(id: "read", cost: Some("focus_cost"))"#).unwrap()],
    )
    .unwrap();
    let set = AttributeSetDef::from_ron(
        r#"(name: "mind", attributes: [(name: "focus", default: 6.0, min: Some(0.0))])"#,
    )
    .unwrap();
    world.insert(owner, AttributeSet::new(&set)).unwrap();
    let read = world
        .resource::<AbilityLibrary>()
        .unwrap()
        .id("read")
        .unwrap();
    grant_ability(&mut world, owner, read).unwrap();
    (world, owner)
}

fn pickup(world: &mut World, x: f64, items: Vec<(&str, u32)>) -> Entity {
    let e = world.spawn();
    world
        .insert(e, WorldTransform::at(wp(x, 0.0, 0.0)))
        .unwrap();
    world
        .insert(
            e,
            Interactable {
                prompt: DROP_PROMPT,
                hold_secs: 0.0,
                range_m: 3.0,
                required_tags: Vec::new(),
                action: InteractAction::Pickup {
                    items: items.into_iter().map(|(i, c)| (i.to_string(), c)).collect(),
                },
                enabled: true,
            },
        )
        .unwrap();
    e
}

fn inv(world: &World, owner: Entity) -> Inventory {
    world.get::<Inventory>(owner).unwrap().clone()
}

fn id(name: &str) -> ItemId {
    catalog().id(name).unwrap()
}

fn txn(ops: Vec<InventoryOp>) -> InventoryTxn {
    InventoryTxn { txn_id: 1, ops }
}

#[test]
fn give_stacks_then_fills_general_slots_within_weight() {
    let (mut world, owner) = world();
    assert_eq!(give(&mut world, owner, "bolt", 12).unwrap(), 12);
    let i = inv(&world, owner);
    assert_eq!(
        i.slot(0),
        Some(Stack {
            item: id("bolt"),
            count: 5
        })
    );
    assert_eq!(
        i.slot(1),
        Some(Stack {
            item: id("bolt"),
            count: 5
        })
    );
    assert_eq!(
        i.slot(2),
        Some(Stack {
            item: id("bolt"),
            count: 2
        })
    );
    // Equipment slots are never filled by a give.
    assert_eq!(give(&mut world, owner, "lamp", 10).unwrap(), 3);
    assert_eq!(inv(&world, owner).slot(6), None);
    // 1.2 kg of bolts and 3 kg of lamps: 3.8 kg left fits 9 more bolts, but only 1 slot is free.
    assert_eq!(give(&mut world, owner, "bolt", 50).unwrap(), 3);
    assert_eq!(take(&mut world, owner, "bolt", 4).unwrap(), 4);
    assert_eq!(inv(&world, owner).count(id("bolt")), 11);
    assert_eq!(
        give(&mut world, owner, "ghost", 1),
        Err(InventoryError::UnknownItem("ghost".into()))
    );
}

#[test]
fn weight_capacity_is_exact_in_grams() {
    let (mut world, owner) = world();
    // 8 kg holds exactly 80 bolts by weight, but 6 slots of 5 hold 30.
    assert_eq!(give(&mut world, owner, "bolt", 80).unwrap(), 30);
    let (mut world, owner) = world_with_cap(0.3);
    assert_eq!(give(&mut world, owner, "bolt", 10).unwrap(), 3);
    assert_eq!(
        give(&mut world, owner, "note", 40).unwrap(),
        40,
        "weightless"
    );
}

fn world_with_cap(kg: f32) -> (World, Entity) {
    let (mut world, owner) = world();
    let mut l = (*layout()).clone();
    l.max_weight_kg = Some(kg);
    world.insert(owner, Inventory::new(Arc::new(l))).unwrap();
    (world, owner)
}

#[test]
fn a_transaction_is_all_or_nothing() {
    let (mut world, owner) = world();
    give(&mut world, owner, "bolt", 7).unwrap();
    let before = inv(&world, owner);
    // The first op is fine, the second names an empty slot: nothing changes.
    let refused = apply_txn(
        &mut world,
        owner,
        &txn(vec![
            InventoryOp::Split {
                from: 0,
                to: 3,
                count: 2,
            },
            InventoryOp::Drop { slot: 4, count: 1 },
        ]),
    );
    assert_eq!(refused, Err(InventoryError::EmptySlot { op: 1, slot: 4 }));
    assert_eq!(inv(&world, owner), before);
    // Both fine: both happen.
    let applied = apply_txn(
        &mut world,
        owner,
        &txn(vec![
            InventoryOp::Split {
                from: 0,
                to: 3,
                count: 2,
            },
            InventoryOp::Drop { slot: 3, count: 2 },
        ]),
    )
    .unwrap();
    assert_eq!(applied.dropped.len(), 1);
    assert_eq!(inv(&world, owner).count(id("bolt")), 5);
}

#[test]
fn equip_needs_a_matching_slot_and_sends_an_event() {
    let (mut world, owner) = world();
    give(&mut world, owner, "lamp", 1).unwrap();
    give(&mut world, owner, "cap", 1).unwrap();
    assert_eq!(
        apply_txn(
            &mut world,
            owner,
            &txn(vec![InventoryOp::Equip { from: 0, to: 7 }])
        ),
        Err(InventoryError::WrongSlot { op: 0 })
    );
    assert_eq!(
        apply_txn(
            &mut world,
            owner,
            &txn(vec![InventoryOp::Equip { from: 0, to: 2 }])
        ),
        Err(InventoryError::WrongSlot { op: 0 }),
        "a general slot is not equipment"
    );
    // A move into an equipment slot is checked the same way.
    assert_eq!(
        apply_txn(
            &mut world,
            owner,
            &txn(vec![InventoryOp::Move {
                from: 1,
                to: 6,
                count: 1
            }])
        ),
        Err(InventoryError::WrongSlot { op: 0 })
    );
    apply_txn(
        &mut world,
        owner,
        &txn(vec![InventoryOp::Equip { from: 0, to: 6 }]),
    )
    .unwrap();
    let i = inv(&world, owner);
    assert_eq!(
        i.slot(6),
        Some(Stack {
            item: id("lamp"),
            count: 1
        })
    );
    assert_eq!(i.slot(0), None);
    world.run_fixed_ticks(1);
    let sent: Vec<ItemEquipped> = world.read_events::<ItemEquipped>();
    assert_eq!(
        sent,
        vec![ItemEquipped {
            owner,
            slot: 6,
            item: id("lamp")
        }]
    );
}

#[test]
fn consume_removes_and_tells_the_game() {
    let (mut world, owner) = world();
    give(&mut world, owner, "note", 5).unwrap();
    let applied = apply_txn(
        &mut world,
        owner,
        &txn(vec![InventoryOp::Consume { slot: 0, count: 2 }]),
    )
    .unwrap();
    assert_eq!(applied.consumed, vec![(id("note"), 2)]);
    assert_eq!(inv(&world, owner).count(id("note")), 3);
    world.run_fixed_ticks(1);
    let sent: Vec<ItemConsumed> = world.read_events::<ItemConsumed>();
    assert_eq!(
        sent,
        vec![ItemConsumed {
            owner,
            item: id("note"),
            count: 2
        }]
    );
}

#[test]
fn pickups_need_reach_and_leave_what_does_not_fit() {
    let (mut world, owner) = world();
    let near = pickup(&mut world, 1.0, vec![("bolt", 40), ("note", 2)]);
    give(&mut world, owner, "note", 1).unwrap();
    let far = pickup(&mut world, 50.0, vec![("bolt", 1)]);
    assert_eq!(
        apply_txn(
            &mut world,
            owner,
            &txn(vec![InventoryOp::Pickup { source: far }])
        ),
        Err(InventoryError::OutOfReach { op: 0 })
    );
    let applied = apply_txn(
        &mut world,
        owner,
        &txn(vec![InventoryOp::Pickup { source: near }]),
    )
    .unwrap();
    // Five free slots of bolts; the notes join the note stack in slot 0.
    assert_eq!(applied.picked_up, vec![(id("bolt"), 25), (id("note"), 2)]);
    let left = world.get::<Interactable>(near).unwrap();
    assert_eq!(
        left.action,
        InteractAction::Pickup {
            items: vec![("bolt".into(), 15)]
        }
    );
    // Nothing more fits: refused, not an empty success.
    assert_eq!(
        apply_txn(
            &mut world,
            owner,
            &txn(vec![InventoryOp::Pickup { source: near }])
        ),
        Err(InventoryError::NothingTaken { op: 0 })
    );
}

#[test]
fn using_a_pickup_fills_the_inventory_and_queued_txns_run_in_owner_order() {
    let (mut world, owner) = world();
    let p = pickup(&mut world, 1.0, vec![("note", 4)]);
    request_use(&mut world, owner, p);
    submit_txn(
        &mut world,
        owner,
        InventoryTxn {
            txn_id: 9,
            ops: vec![InventoryOp::Consume { slot: 0, count: 1 }],
        },
    );
    submit_txn(
        &mut world,
        owner,
        InventoryTxn {
            txn_id: 3,
            ops: vec![InventoryOp::Consume { slot: 0, count: 1 }],
        },
    );
    run_interaction(&mut world);
    assert!(
        world.get::<Interactable>(p).is_none(),
        "an emptied pickup is gone"
    );
    assert_eq!(inv(&world, owner).count(id("note")), 2);
    assert!(
        world.get::<Carried>(owner).is_none(),
        "not the simple counter"
    );
    world.run_fixed_ticks(1);
    let results: Vec<u32> = world
        .read_events::<InventoryTxnResult>()
        .into_iter()
        .map(|r| r.txn_id)
        .collect();
    assert_eq!(results, vec![3, 9]);
}

// ---------- The conservation gate ----------

/// Every pickup the test knows of, alive or not.
fn ledger(world: &World, owner: Entity, pickups: &[Entity]) -> BTreeMap<String, u64> {
    let cat = catalog();
    let mut total = BTreeMap::new();
    let i = inv(world, owner);
    for def in cat.defs() {
        total.insert(def.id.clone(), i.count(cat.id(&def.id).unwrap()));
    }
    for &p in pickups {
        if let Some(Interactable {
            action: InteractAction::Pickup { items },
            ..
        }) = world.get::<Interactable>(p)
        {
            for (name, count) in items {
                *total.entry(name.clone()).or_insert(0) += u64::from(*count);
            }
        }
    }
    total
}

fn pickups_state(world: &World, pickups: &[Entity]) -> Vec<Option<Interactable>> {
    pickups
        .iter()
        .map(|&p| world.get::<Interactable>(p).cloned())
        .collect()
}

fn check_limits(world: &World, owner: Entity) {
    let cat = catalog();
    let i = inv(world, owner);
    for (n, slot) in i.slots().iter().enumerate() {
        if let Some(s) = slot {
            let def = cat.def(s.item).unwrap();
            assert!(s.count >= 1 && s.count <= def.max_stack, "slot {n}: {s:?}");
            if let SlotKind::Equipment(tag) = &i.layout().slots[n] {
                assert_eq!(def.equip.as_deref(), Some(tag.as_str()), "slot {n}");
            }
        }
    }
    assert!(i.weight_g(&cat) <= 8_000, "over capacity");
}

fn random_op(rng: &mut Rng, pickups: &[Entity], full: &[u16]) -> InventoryOp {
    // Mostly slots in range and counts that could be right, some past either.
    let slot = |rng: &mut Rng| {
        (if rng.chance(0.95) {
            rng.range_u32(0..8)
        } else {
            rng.range_u32(8..12)
        }) as u16
    };
    // A source slot that holds something, most of the time.
    let from = |rng: &mut Rng| {
        if !full.is_empty() && rng.chance(0.8) {
            full[rng.range_u32(0..full.len() as u32) as usize]
        } else {
            slot(rng)
        }
    };
    let count = |rng: &mut Rng| {
        if rng.chance(0.9) {
            rng.range_u32(1..4)
        } else {
            rng.range_u32(0..9)
        }
    };
    // Now and then, use an item (GAME-18).
    if rng.chance(0.04) {
        return InventoryOp::Use { slot: from(rng) };
    }
    match rng.range_u32(0..6) {
        0 => InventoryOp::Move {
            from: from(rng),
            to: slot(rng),
            count: count(rng),
        },
        1 => InventoryOp::Split {
            from: from(rng),
            to: slot(rng),
            count: count(rng),
        },
        2 => InventoryOp::Equip {
            from: from(rng),
            to: slot(rng),
        },
        3 => InventoryOp::Drop {
            slot: from(rng),
            count: count(rng),
        },
        4 => InventoryOp::Consume {
            slot: from(rng),
            count: count(rng),
        },
        _ => InventoryOp::Pickup {
            source: pickups[rng.range_u32(0..pickups.len() as u32) as usize],
        },
    }
}

#[test]
fn random_transactions_conserve_items_and_respect_limits() {
    const WORLDS: u32 = 500;
    const TXNS: u32 = 100;
    let names = ["bolt", "lamp", "note", "cap"];
    let mut rng = Rng::stream(0x1A7E_0017, StreamId(17));
    let (mut ok, mut refused, mut uses) = (0u32, 0u32, 0u32);
    for _ in 0..WORLDS {
        let (mut world, owner) = world();
        let mut pickups = Vec::new();
        for _ in 0..rng.range_u32(1..5) {
            let x = if rng.chance(0.8) { 1.0 } else { 40.0 };
            let items = (0..rng.range_u32(1..4))
                .map(|_| (names[rng.range_u32(0..4) as usize], rng.range_u32(1..15)))
                .collect();
            pickups.push(pickup(&mut world, x, items));
        }
        for name in names {
            give(&mut world, owner, name, rng.range_u32(0..6)).unwrap();
        }
        let mut consumed: BTreeMap<String, u64> = BTreeMap::new();
        let start = ledger(&world, owner, &pickups);
        let mut expected = start.clone();
        for t in 0..TXNS {
            // Now and then, authority code gives or takes.
            if rng.chance(0.05) {
                let name = names[rng.range_u32(0..4) as usize];
                let n = rng.range_u32(0..8);
                let delta = if rng.chance(0.5) {
                    i64::from(give(&mut world, owner, name, n).unwrap())
                } else {
                    -i64::from(take(&mut world, owner, name, n).unwrap())
                };
                let e = expected.get_mut(name).unwrap();
                *e = (*e as i64 + delta) as u64;
            }
            let full: Vec<u16> = inv(&world, owner)
                .slots()
                .iter()
                .enumerate()
                .filter(|(_, s)| s.is_some())
                .map(|(i, _)| i as u16)
                .collect();
            let n = if rng.chance(0.7) {
                1
            } else {
                rng.range_u32(2..5)
            };
            let ops = (0..n)
                .map(|_| random_op(&mut rng, &pickups, &full))
                .collect();
            let tx = InventoryTxn { txn_id: t, ops };
            let before_inv = inv(&world, owner);
            let before_pickups = pickups_state(&world, &pickups);
            match apply_txn(&mut world, owner, &tx) {
                Ok(applied) => {
                    ok += 1;
                    pickups.extend(applied.dropped);
                    for (item, n) in applied.consumed {
                        let name = catalog().def(item).unwrap().id.clone();
                        *consumed.entry(name.clone()).or_insert(0) += u64::from(n);
                        *expected.get_mut(&name).unwrap() -= u64::from(n);
                    }
                    // A `Use` used up one, and only when its ability activated.
                    if let Some((item, _key)) = applied.used {
                        uses += 1;
                        let name = catalog().def(item).unwrap().id.clone();
                        *expected.get_mut(&name).unwrap() -= 1;
                    }
                }
                Err(_) => {
                    refused += 1;
                    assert_eq!(
                        inv(&world, owner),
                        before_inv,
                        "a refused txn changed nothing"
                    );
                    assert_eq!(pickups_state(&world, &pickups), before_pickups);
                }
            }
            check_limits(&world, owner);
            assert_eq!(ledger(&world, owner, &pickups), expected, "txn {t}: {tx:?}");
        }
    }
    assert_eq!(ok + refused, WORLDS * TXNS);
    assert!(
        ok > 10_000 && refused > 10_000,
        "{ok} applied, {refused} refused"
    );
    println!("{ok} applied, {refused} refused, {uses} uses");
    assert!(uses > 150, "only {uses} uses applied");
}

// ---------- Loot ----------

fn loot(defs: &str) -> Result<LootTables, GameplayError> {
    let defs: Vec<LootTableDef> = defs
        .split("---")
        .map(|t| LootTableDef::from_ron(t).unwrap())
        .collect();
    LootTables::new(defs, &catalog())
}

#[test]
fn loot_tables_are_checked_against_items_and_each_other() {
    assert!(loot(r#"(id: "a", rolls: (1, 1), entries: [(weight: 1, kind: Item(id: "bolt", min: 1, max: 2))])"#).is_ok());
    for bad in [
        r#"(id: "a", rolls: (1, 1), entries: [(weight: 1, kind: Item(id: "ghost", min: 1, max: 2))])"#,
        r#"(id: "a", rolls: (1, 1), entries: [(weight: 1, kind: Table("b"))])"#,
        r#"(id: "a", rolls: (1, 1), entries: [(weight: 1, kind: Table("b"))])---(id: "b", rolls: (1, 1), entries: [(weight: 1, kind: Table("a"))])"#,
        r#"(id: "a", rolls: (1, 1), entries: [(weight: 1, kind: Table("a"))])"#,
    ] {
        assert!(loot(bad).is_err(), "{bad}");
    }
    // Nine deep is one past the cap.
    let chain: Vec<String> = (0..=MAX_LOOT_DEPTH)
        .map(|i| {
            let kind = if i == MAX_LOOT_DEPTH {
                "Nothing".to_string()
            } else {
                format!("Table(\"t{}\")", i + 1)
            };
            format!(r#"(id: "t{i}", rolls: (1, 1), entries: [(weight: 1, kind: {kind})])"#)
        })
        .collect();
    assert!(loot(&chain.join("---")).is_err());
    assert!(loot(&chain[1..].join("---")).is_ok());
    for bad in [
        r#"(id: "a", rolls: (2, 1), entries: [(weight: 1, kind: Nothing)])"#,
        r#"(id: "a", rolls: (1, 1), entries: [(weight: 0, kind: Nothing)])"#,
        r#"(id: "a", rolls: (1, 1), entries: [])"#,
        r#"(id: "a", rolls: (1, 1), entries: [(weight: 1, kind: Item(id: "bolt", min: 3, max: 2))])"#,
    ] {
        assert!(LootTableDef::from_ron(bad).is_err(), "{bad}");
    }
}

#[test]
fn loot_rolls_follow_the_declared_weights() {
    // Weights 1, 2, 3, 4 over four outcomes, one through a nested table.
    let tables = loot(
        r#"(id: "chest", rolls: (1, 1), entries: [
            (weight: 1, kind: Item(id: "bolt", min: 1, max: 1)),
            (weight: 2, kind: Item(id: "note", min: 1, max: 1)),
            (weight: 3, kind: Table("inner")),
            (weight: 4, kind: Nothing),
        ])---(id: "inner", rolls: (1, 1), entries: [(weight: 5, kind: Item(id: "cap", min: 1, max: 1))])"#,
    )
    .unwrap();
    let chest = tables.table("chest").unwrap();
    const ROLLS: u32 = 1_000_000;
    let histogram = simulate_loot(&tables, &catalog(), chest, ROLLS, 77);
    let observed = [
        histogram.get("bolt").copied().unwrap_or(0),
        histogram.get("note").copied().unwrap_or(0),
        histogram.get("cap").copied().unwrap_or(0),
    ];
    let nothing = u64::from(ROLLS) - observed.iter().sum::<u64>();
    let counts = [observed[0], observed[1], observed[2], nothing];
    let chi2: f64 = counts
        .iter()
        .zip([1.0, 2.0, 3.0, 4.0])
        .map(|(&o, w)| {
            let e = f64::from(ROLLS) * w / 10.0;
            (o as f64 - e).powi(2) / e
        })
        .sum();
    // Three degrees of freedom: p > 0.01 is χ² < 11.345.
    assert!(chi2 < 11.345, "χ² {chi2} for {counts:?}");
}

#[test]
fn loot_is_the_same_for_the_same_container_and_roll() {
    let tables = loot(
        r#"(id: "crate", rolls: (1, 4), entries: [
            (weight: 3, kind: Item(id: "bolt", min: 1, max: 5)),
            (weight: 1, kind: Item(id: "lamp", min: 1, max: 1), rarity: 2),
            (weight: 2, kind: Item(id: "cap", min: 1, max: 3), required_tags: ["Role.Scout"]),
        ])"#,
    )
    .unwrap();
    let table = tables.table("crate").unwrap();
    let roll = |container: u64, index: u64, ctx: &LootCtx| {
        let mut out = Vec::new();
        tables.roll(
            table,
            ctx,
            &mut loot_rng(42, EntityGuid(container), index),
            &mut out,
        );
        out
    };
    let none = LootCtx::default();
    assert_eq!(roll(7, 0, &none), roll(7, 0, &none));
    let differs = (0..20).any(|i| roll(7, i, &none) != roll(8, i, &none));
    assert!(differs, "containers roll their own loot");
    // Without the tag, caps never drop; with it, they do.
    assert!((0..200).all(|i| roll(7, i, &none).iter().all(|d| d.item != id("cap"))));
    let mut registry = TagRegistry::new();
    let scout = registry.register("Role.Scout").unwrap();
    let mut tags = TagSet::new();
    tags.insert(scout, &registry);
    let ctx = LootCtx {
        tags: Some(&tags),
        registry: Some(&registry),
    };
    assert!((0..200).any(|i| roll(7, i, &ctx).iter().any(|d| d.item == id("cap"))));
    // Rarity rides along.
    assert!((0..200).any(|i| roll(7, i, &none)
        .iter()
        .any(|d| d.item == id("lamp") && d.rarity == 2)));
}

#[test]
fn gameplay_assets_include_items_layouts_and_loot() {
    let files = [
        ("a.item.ron", r#"(id: "x", name: 1, max_stack: 0)"#),
        ("b.inventory.ron", r#"(name: "p", slots: [General])"#),
        ("c.loot.ron", r#"(id: "c", rolls: (1, 1), entries: [])"#),
        ("d.txt", "ignored"),
    ];
    let paths: Vec<String> = files.iter().map(|(p, _)| p.to_string()).collect();
    let (findings, checked) = validate_gameplay_assets(&paths, |p| {
        Ok(files.iter().find(|(f, _)| *f == p).unwrap().1.to_string())
    });
    assert_eq!(checked, 3);
    let bad: Vec<&str> = findings.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(bad, vec!["a.item.ron", "c.loot.ron"]);
}
