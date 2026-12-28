//! Abilities (GAME-18): activation checks in order, the commit, data tasks, custom logic, every
//! end reason, item use, determinism and snapshots. Ruling: `reviews/p5/game18-ruling.md`.

use std::sync::{Arc, Mutex};

use euc_ecs::{Entity, World, WorldDesc};
use euc_gameplay::*;
use euc_math::{Rng, StreamId};

const SET: &str = r#"(
    name: "character",
    attributes: [
        (name: "health", default: 100.0, min: Some(0.0), max: Some(200.0)),
        (name: "mana", default: 50.0, min: Some(0.0)),
        (name: "speed", default: 1.0),
    ],
)"#;

const TAGS: &[&str] = &[
    "Ability.Attack",
    "Ability.Attack.Melee",
    "Ability.Move",
    "Anim.Notify.Hit",
    "Cooldown.Fireball",
    "Input.Released",
    "Input.Released.Primary",
    "State.Casting",
    "State.Hasted",
    "State.Silenced",
    "State.Stunned",
    "State.Armed",
    "State.Burning",
];

const EFFECTS: &[&str] = &[
    r#"(name: "mana_cost", duration: Instant,
        modifiers: [(attribute: "mana", op: Add, magnitude: -20.0)])"#,
    r#"(name: "health_cost", duration: Instant,
        modifiers: [(attribute: "health", op: Add, magnitude: -10.0)])"#,
    r#"(name: "fireball_cd", duration: Duration(secs: 0.5),
        granted_tags: ["Cooldown.Fireball"])"#,
    r#"(name: "haste", duration: Infinite,
        modifiers: [(attribute: "speed", op: Multiply, magnitude: 2.0)],
        granted_tags: ["State.Hasted"])"#,
    r#"(name: "burn", duration: Duration(secs: 10.0),
        modifiers: [(attribute: "health", op: Add, magnitude: -1.0)],
        granted_tags: ["State.Burning"])"#,
    r#"(name: "heal", duration: Instant,
        modifiers: [(attribute: "health", op: Add, magnitude: 5.0)])"#,
    r#"(name: "slow_mult", duration: Instant,
        modifiers: [(attribute: "speed", op: Multiply, magnitude: 0.5)])"#,
    r#"(name: "silenced_only", duration: Instant, required_tags: ["State.Silenced"],
        modifiers: [(attribute: "mana", op: Add, magnitude: -1.0)])"#,
];

const ABILITIES: &[&str] = &[
    // Pays 20 mana, cools down 0.5 s, holds State.Casting for 3 ticks (1/60 s each).
    r#"(id: "fireball", ability_tags: ["Ability.Attack"],
        blocked_by_tags: ["State.Silenced", "State.Stunned"],
        cost: Some("mana_cost"), cooldown: Some("fireball_cd"),
        granted_tags_while_active: ["State.Casting"],
        tasks: [WaitSecs(secs: 0.05), ApplyEffect(effect: "heal", to: Target)])"#,
    r#"(id: "sprint", ability_tags: ["Ability.Move"],
        tasks: [ApplyEffect(effect: "haste", until_end: true),
                WaitSignal(tag: "Input.Released"), End])"#,
    r#"(id: "slash", ability_tags: ["Ability.Attack.Melee"], required_tags: ["State.Armed"],
        cancel_abilities_with_tags: ["Ability.Move"],
        tasks: [WaitSignal(tag: "Anim.Notify.Hit", timeout_secs: Some(0.1)),
                ApplyEffect(effect: "burn", to: Target),
                WaitSecs(secs: 0.1),
                RemoveEffect(effect: "burn")])"#,
    r#"(id: "blood_magic", cost: Some("health_cost"), tasks: [])"#,
    r#"(id: "silent_cost", cost: Some("silenced_only"))"#,
];

fn world() -> World {
    let mut world = World::new(WorldDesc::default());
    let table = TagTable {
        tags: TAGS.iter().map(|t| t.to_string()).collect(),
        redirects: Vec::new(),
    };
    let tags = TagRegistry::from_table(&table).unwrap();
    let mut effects = EffectLibrary::new();
    for e in EFFECTS {
        effects
            .add(GameplayEffect::from_ron(e).unwrap(), &tags)
            .unwrap();
    }
    world.insert_resource(tags);
    world.insert_resource(effects);
    CombatPlugin.install(&mut world);
    let defs = ABILITIES
        .iter()
        .map(|a| AbilityDef::from_ron(a).unwrap())
        .collect();
    install_abilities(&mut world, defs).unwrap();
    world
}

fn pawn(world: &mut World) -> Entity {
    let e = world.spawn();
    let def = AttributeSetDef::from_ron(SET).unwrap();
    world.insert(e, AttributeSet::new(&def)).unwrap();
    world.insert(e, TagSet::new()).unwrap();
    e
}

fn id(world: &World, name: &str) -> AbilityId {
    world
        .resource::<AbilityLibrary>()
        .unwrap()
        .id(name)
        .unwrap()
}

fn tag(world: &World, name: &str) -> TagId {
    world.resource::<TagRegistry>().unwrap().get(name).unwrap()
}

fn has(world: &World, e: Entity, name: &str) -> bool {
    world.get::<TagSet>(e).unwrap().has(tag(world, name))
}

fn add_tag(world: &mut World, e: Entity, name: &str) {
    let registry = world.resource::<TagRegistry>().unwrap().clone();
    let t = registry.get(name).unwrap();
    world.get_mut::<TagSet>(e).unwrap().insert(t, &registry);
}

fn current(world: &World, e: Entity, name: &str) -> f32 {
    world.get::<AttributeSet>(e).unwrap().current(name).unwrap()
}

fn base(world: &World, e: Entity, name: &str) -> f32 {
    let set = world.get::<AttributeSet>(e).unwrap();
    set.get(set.id(name).unwrap()).unwrap().base
}

fn granted(world: &mut World, names: &[&str]) -> Entity {
    let e = pawn(world);
    for n in names {
        let a = id(world, n);
        grant_ability(world, e, a).unwrap();
    }
    e
}

fn active(world: &World, e: Entity, name: &str) -> bool {
    world
        .get::<AbilitySystem>(e)
        .is_some_and(|s| s.is_active(id(world, name)))
}

fn ended(world: &World) -> Vec<(AbilityId, AbilityEndReason)> {
    world
        .read_events::<AbilityEnded>()
        .into_iter()
        .map(|e| (e.ability, e.reason))
        .collect()
}

#[test]
fn every_activation_failure_in_its_order() {
    let mut w = world();
    let fireball = id(&w, "fireball");
    let slash = id(&w, "slash");
    let e = pawn(&mut w);
    assert_eq!(
        try_activate(&mut w, e, fireball, None),
        Err(ActivationFailure::NotGranted)
    );
    let e = granted(&mut w, &["fireball", "slash", "silent_cost"]);
    assert_eq!(
        try_activate(&mut w, e, slash, None),
        Err(ActivationFailure::MissingTags)
    );
    add_tag(&mut w, e, "State.Stunned");
    assert_eq!(
        try_activate(&mut w, e, fireball, None),
        Err(ActivationFailure::BlockedByTags)
    );
    let registry = w.resource::<TagRegistry>().unwrap().clone();
    let stunned = tag(&w, "State.Stunned");
    w.get_mut::<TagSet>(e).unwrap().remove(stunned, &registry);
    try_activate(&mut w, e, fireball, None).unwrap();
    assert_eq!(
        try_activate(&mut w, e, fireball, None),
        Err(ActivationFailure::AlreadyActive)
    );
    w.run_fixed_ticks(5);
    assert!(!active(&w, e, "fireball"));
    assert_eq!(
        try_activate(&mut w, e, fireball, None),
        Err(ActivationFailure::OnCooldown)
    );
    w.run_fixed_ticks(40);
    // 50 mana, 20 a cast: two more casts and the third cannot be paid.
    try_activate(&mut w, e, fireball, None).unwrap();
    w.run_fixed_ticks(31);
    assert_eq!(base(&w, e, "mana"), 10.0);
    assert_eq!(
        try_activate(&mut w, e, fireball, None),
        Err(ActivationFailure::CannotAfford)
    );
    // A cost whose own required tags the owner lacks cannot be paid either.
    let silent = id(&w, "silent_cost");
    assert_eq!(
        try_activate(&mut w, e, silent, None),
        Err(ActivationFailure::CannotAfford)
    );
}

#[test]
fn too_many_active_is_refused_at_eight() {
    let mut w = world();
    let mut defs: Vec<AbilityDef> = (0..9)
        .map(|i| {
            AbilityDef::from_ron(&format!(
                r#"(id: "wait{i}", tasks: [WaitSignal(tag: "Input.Released")])"#
            ))
            .unwrap()
        })
        .collect();
    defs.extend(ABILITIES.iter().map(|a| AbilityDef::from_ron(a).unwrap()));
    // A fresh effect library: the first install already added fireball's while-active effect.
    let tags = w.resource::<TagRegistry>().unwrap().clone();
    let mut effects = EffectLibrary::new();
    for e in EFFECTS {
        effects
            .add(GameplayEffect::from_ron(e).unwrap(), &tags)
            .unwrap();
    }
    w.insert_resource(effects);
    install_abilities(&mut w, defs).unwrap();
    let names: Vec<String> = (0..9).map(|i| format!("wait{i}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let e = granted(&mut w, &refs);
    for n in &refs[..MAX_ACTIVE_ABILITIES] {
        let a = id(&w, n);
        try_activate(&mut w, e, a, None).unwrap();
    }
    let last = id(&w, refs[8]);
    assert_eq!(
        try_activate(&mut w, e, last, None),
        Err(ActivationFailure::TooManyActive)
    );
}

#[test]
fn the_cost_is_a_base_change_even_on_health_with_a_damage_taker() {
    let mut w = world();
    let e = granted(&mut w, &["blood_magic"]);
    w.insert(e, DamageTaker::default()).unwrap();
    let a = id(&w, "blood_magic");
    try_activate(&mut w, e, a, None).unwrap();
    assert_eq!(base(&w, e, "health"), 90.0);
    w.run_fixed_ticks(1);
    // Nothing went through the damage pipeline.
    assert!(w.read_events::<Damaged>().is_empty());
    assert_eq!(current(&w, e, "health"), 90.0);
    // An empty task list completes at once.
    assert_eq!(ended(&w), [(a, AbilityEndReason::Completed)]);
}

#[test]
fn while_active_tags_cooldown_and_wait_secs_run_on_the_tick() {
    let mut w = world();
    let e = granted(&mut w, &["fireball"]);
    let target = pawn(&mut w);
    let fireball = id(&w, "fireball");
    let key = try_activate(&mut w, e, fireball, Some(target)).unwrap();
    assert_eq!(key.slot, 0);
    assert!(has(&w, e, "State.Casting"));
    assert!(has(&w, e, "Cooldown.Fireball"));
    assert_eq!(current(&w, e, "mana"), 30.0);
    // 0.05 s at 60 Hz is 3 ticks.
    w.run_fixed_ticks(2);
    assert!(active(&w, e, "fireball"));
    assert_eq!(current(&w, target, "health"), 100.0);
    w.run_fixed_ticks(1);
    assert!(!active(&w, e, "fireball"));
    assert_eq!(current(&w, target, "health"), 105.0);
    assert!(!has(&w, e, "State.Casting"));
    assert!(has(&w, e, "Cooldown.Fireball"));
    assert_eq!(ended(&w), [(fireball, AbilityEndReason::Completed)]);
    w.run_fixed_ticks(30);
    assert!(!has(&w, e, "Cooldown.Fireball"));
}

#[test]
fn a_signal_resumes_a_wait_and_until_end_effects_go_at_the_end() {
    let mut w = world();
    let e = granted(&mut w, &["sprint"]);
    let sprint = id(&w, "sprint");
    try_activate(&mut w, e, sprint, None).unwrap();
    assert_eq!(current(&w, e, "speed"), 2.0);
    // A signal for another owner, and one with no wait, change nothing.
    let other = pawn(&mut w);
    let released = tag(&w, "Input.Released.Primary");
    w.send_event(AbilitySignal {
        owner: other,
        tag: released,
    });
    w.send_event(AbilitySignal {
        owner: e,
        tag: tag(&w, "Anim.Notify.Hit"),
    });
    w.run_fixed_ticks(30);
    assert!(active(&w, e, "sprint"));
    // A signal under the waited tag matches; it reaches the abilities on the following run.
    w.send_event(AbilitySignal {
        owner: e,
        tag: released,
    });
    w.run_fixed_ticks(1);
    assert!(active(&w, e, "sprint"));
    w.run_fixed_ticks(1);
    assert!(!active(&w, e, "sprint"));
    assert_eq!(current(&w, e, "speed"), 1.0);
    assert!(!has(&w, e, "State.Hasted"));
}

#[test]
fn a_timeout_moves_on_and_remove_effect_takes_what_the_ability_applied() {
    let mut w = world();
    let e = granted(&mut w, &["slash"]);
    add_tag(&mut w, e, "State.Armed");
    let target = pawn(&mut w);
    let slash = id(&w, "slash");
    try_activate(&mut w, e, slash, Some(target)).unwrap();
    // 0.1 s timeout = 6 ticks, then burn on the target, then 6 more, then it is removed.
    w.run_fixed_ticks(6);
    assert!(has(&w, target, "State.Burning"));
    w.run_fixed_ticks(6);
    assert!(!has(&w, target, "State.Burning"));
    assert!(!active(&w, e, "slash"));
}

#[test]
fn every_way_to_cancel() {
    let mut w = world();
    let e = granted(&mut w, &["sprint", "slash"]);
    add_tag(&mut w, e, "State.Armed");
    let sprint = id(&w, "sprint");
    let slash = id(&w, "slash");

    try_activate(&mut w, e, sprint, None).unwrap();
    assert!(cancel_ability(&mut w, e, sprint));
    assert!(!cancel_ability(&mut w, e, sprint));
    assert_eq!(current(&w, e, "speed"), 1.0);
    w.run_fixed_ticks(1);
    assert_eq!(ended(&w), [(sprint, AbilityEndReason::Cancelled)]);

    // Slash cancels what has an Ability.Move tag.
    try_activate(&mut w, e, sprint, None).unwrap();
    try_activate(&mut w, e, slash, Some(e)).unwrap();
    assert!(!active(&w, e, "sprint"));
    assert!(active(&w, e, "slash"));
    w.run_fixed_ticks(1);
    assert_eq!(ended(&w), [(sprint, AbilityEndReason::Cancelled)]);

    // Revoking an active ability cancels it.
    assert!(revoke_ability(&mut w, e, slash));
    assert!(!active(&w, e, "slash"));
    assert!(!w.get::<AbilitySystem>(e).unwrap().is_granted(slash));
    w.run_fixed_ticks(1);
    assert_eq!(ended(&w), [(slash, AbilityEndReason::Cancelled)]);
}

#[test]
fn a_missing_target_or_a_lost_system_interrupts() {
    let mut w = world();
    let e = granted(&mut w, &["fireball", "sprint"]);
    let target = pawn(&mut w);
    let fireball = id(&w, "fireball");
    try_activate(&mut w, e, fireball, Some(target)).unwrap();
    w.despawn(target).unwrap();
    w.run_fixed_ticks(3);
    assert_eq!(ended(&w), [(fireball, AbilityEndReason::Interrupted)]);
    assert!(!has(&w, e, "State.Casting"));

    let sprint = id(&w, "sprint");
    try_activate(&mut w, e, sprint, None).unwrap();
    w.run_fixed_ticks(1);
    w.remove::<AbilitySystem>(e).unwrap();
    w.run_fixed_ticks(1);
    assert_eq!(ended(&w), [(sprint, AbilityEndReason::Interrupted)]);
    // Its until_end effect came off the owner, which is still alive.
    assert_eq!(current(&w, e, "speed"), 1.0);
}

#[derive(Default)]
struct Log(Mutex<Vec<String>>);

struct Recorder(Arc<Log>);

impl AbilityLogic for Recorder {
    fn on_activate(&self, ctx: &mut AbilityCtx) {
        self.0
             .0
            .lock()
            .unwrap()
            .push(format!("activate {}", ctx.key.slot));
    }
    fn on_task_event(&self, ctx: &mut AbilityCtx, event: AbilityTaskEvent) {
        self.0
             .0
            .lock()
            .unwrap()
            .push(format!("{event:?}").split(' ').next().unwrap().into());
        if matches!(event, AbilityTaskEvent::EffectApplied { .. }) {
            ctx.end();
        }
    }
    fn on_end(&self, _ctx: &mut AbilityCtx, reason: AbilityEndReason) {
        self.0 .0.lock().unwrap().push(format!("end {reason:?}"));
    }
}

#[test]
fn logic_sees_activation_task_events_and_its_end_requests_run_after() {
    let mut w = world();
    let log = Arc::new(Log::default());
    let library = w.resource::<AbilityLibrary>().unwrap().clone();
    w.resource_mut::<AbilityLogicRegistry>()
        .unwrap()
        .register(&library, "sprint", Recorder(log.clone()))
        .unwrap();
    assert!(w
        .resource_mut::<AbilityLogicRegistry>()
        .unwrap()
        .register(&library, "nope", Recorder(log.clone()))
        .is_err());
    let e = granted(&mut w, &["sprint"]);
    let sprint = id(&w, "sprint");
    try_activate(&mut w, e, sprint, None).unwrap();
    // The logic ended it from the first effect's event: the wait never started.
    assert!(!active(&w, e, "sprint"));
    assert_eq!(current(&w, e, "speed"), 1.0);
    assert_eq!(
        *log.0.lock().unwrap(),
        ["activate 0", "EffectApplied", "end Completed"]
    );
}

#[test]
fn load_errors() {
    let tags = TagRegistry::from_table(&TagTable {
        tags: TAGS.iter().map(|t| t.to_string()).collect(),
        redirects: Vec::new(),
    })
    .unwrap();
    let mut effects = EffectLibrary::new();
    for e in EFFECTS {
        effects
            .add(GameplayEffect::from_ron(e).unwrap(), &tags)
            .unwrap();
    }
    let bad = [
        r#"(id: "a", cost: Some("haste"))"#,
        r#"(id: "a", cost: Some("slow_mult"))"#,
        r#"(id: "a", cooldown: Some("heal"))"#,
        r#"(id: "a", cost: Some("nope"))"#,
        r#"(id: "a", blocked_by_tags: ["Not.A.Tag"])"#,
        r#"(id: "a", tasks: [WaitSignal(tag: "Not.A.Tag")])"#,
        r#"(id: "a", tasks: [TraceTarget(reach_m: 5.0, required_tags: ["Not.A.Tag"])])"#,
        r#"(id: "a", tasks: [TraceTarget(reach_m: 5.0, blocked_by_tags: ["Not.A.Tag"])])"#,
        r#"(id: "a", tasks: [ApplyEffect(effect: "heal"), RemoveEffect(effect: "heal")])"#,
    ];
    for b in bad {
        let def = AbilityDef::from_ron(b).unwrap();
        assert!(AbilityLibrary::check(&def, &tags, &effects).is_err(), "{b}");
    }
    let nine = (0..9)
        .map(|_| r#"ApplyEffect(effect: "burn")"#)
        .collect::<Vec<_>>()
        .join(", ");
    let def = AbilityDef::from_ron(&format!(r#"(id: "a", tasks: [{nine}])"#)).unwrap();
    assert!(AbilityLibrary::check(&def, &tags, &effects).is_err());
    for b in [
        r#"(id: "A")"#,
        r#"(id: "a", tasks: [WaitSecs(secs: 0.0)])"#,
        r#"(id: "a", tasks: [RemoveEffect(effect: "burn")])"#,
    ] {
        assert!(AbilityDef::from_ron(b).is_err(), "{b}");
    }
    for trace in [
        "reach_m: 0.0",
        "reach_m: -1.0",
        "reach_m: 1000.5",
        "reach_m: inf",
        "reach_m: NaN",
        "reach_m: 5.0, radius_m: -0.1",
        "reach_m: 5.0, radius_m: 2.1",
        "reach_m: 5.0, radius_m: NaN",
        "reach_m: 5.0, layers: (0)",
    ] {
        let b = format!(r#"(id: "a", tasks: [End, TraceTarget({trace})])"#);
        let error = AbilityDef::from_ron(&b).unwrap_err().to_string();
        assert!(error.contains("`a`") && error.contains("task 1"), "{error}");
    }
    let most = r#"(id: "a", tasks: [TraceTarget(reach_m: 1000.0, radius_m: 2.0)])"#;
    AbilityDef::from_ron(most).unwrap();
    let twice = vec![
        AbilityDef::from_ron(r#"(id: "a")"#).unwrap(),
        AbilityDef::from_ron(r#"(id: "a")"#).unwrap(),
    ];
    assert!(AbilityLibrary::build(twice, &tags, &mut effects).is_err());
}

const ITEMS: &str = r#"(id: "potion", name: 1, max_stack: 5, use_ability: Some("fireball"))"#;

fn with_items(w: &mut World, e: Entity, count: u32) {
    let potion = ItemDef::from_ron(ITEMS).unwrap();
    let plain = ItemDef::from_ron(r#"(id: "rock", name: 2, max_stack: 5)"#).unwrap();
    w.insert_resource(ItemCatalog::new(vec![potion, plain]).unwrap());
    let layout =
        InventoryLayout::from_ron(r#"(name: "bag", slots: [General, General, General])"#).unwrap();
    w.insert(e, Inventory::new(std::sync::Arc::new(layout)))
        .unwrap();
    give(w, e, "potion", count).unwrap();
    give(w, e, "rock", 1).unwrap();
}

fn count(w: &World, e: Entity, item: &str) -> u64 {
    let catalog = w.resource::<ItemCatalog>().unwrap();
    w.get::<Inventory>(e)
        .unwrap()
        .count(catalog.id(item).unwrap())
}

#[test]
fn using_an_item_activates_its_ability_or_refuses_the_whole_transaction() {
    let mut w = world();
    let e = granted(&mut w, &["fireball"]);
    with_items(&mut w, e, 3);
    let use_op = |slot| InventoryTxn {
        txn_id: 1,
        ops: vec![InventoryOp::Use { slot }],
    };
    let applied = apply_txn(&mut w, e, &use_op(0)).unwrap();
    assert!(applied.used.is_some());
    assert_eq!(count(&w, e, "potion"), 2);
    assert!(active(&w, e, "fireball"));
    w.run_fixed_ticks(1);
    assert_eq!(w.read_events::<ItemUsed>().len(), 1);
    // On cooldown: refused, nothing lost.
    let err = apply_txn(&mut w, e, &use_op(0)).unwrap_err();
    assert!(matches!(
        err,
        InventoryError::Activation {
            failure: ActivationFailure::AlreadyActive,
            ..
        }
    ));
    w.run_fixed_ticks(5);
    let err = apply_txn(&mut w, e, &use_op(0)).unwrap_err();
    assert!(matches!(
        err,
        InventoryError::Activation {
            failure: ActivationFailure::OnCooldown,
            ..
        }
    ));
    assert_eq!(count(&w, e, "potion"), 2);
    // A rock has no use; two uses in one transaction are refused.
    assert!(matches!(
        apply_txn(&mut w, e, &use_op(1)),
        Err(InventoryError::NotUsable { .. })
    ));
    w.run_fixed_ticks(40);
    let two = InventoryTxn {
        txn_id: 2,
        ops: vec![InventoryOp::Use { slot: 0 }, InventoryOp::Use { slot: 0 }],
    };
    assert!(matches!(
        apply_txn(&mut w, e, &two),
        Err(InventoryError::OneUsePerTxn { op: 1 })
    ));
    assert_eq!(count(&w, e, "potion"), 2);
    // Not granted: refused too.
    let other = pawn(&mut w);
    with_items(&mut w, other, 1);
    assert!(matches!(
        apply_txn(&mut w, other, &use_op(0)),
        Err(InventoryError::Activation {
            failure: ActivationFailure::NotGranted,
            ..
        })
    ));
    assert_eq!(count(&w, other, "potion"), 1);
}

/// One seeded run: pawns with every ability, random activations, cancels and signals.
fn scenario(seed: u64) -> (Vec<String>, Vec<String>) {
    let mut w = world();
    let mut rng = Rng::stream(seed, StreamId::from_name("game18.scenario"));
    let names = ["fireball", "sprint", "slash", "blood_magic"];
    let pawns: Vec<Entity> = (0..3)
        .map(|_| {
            let e = granted(&mut w, &names);
            add_tag(&mut w, e, "State.Armed");
            e
        })
        .collect();
    let signals = [
        "Input.Released",
        "Anim.Notify.Hit",
        "Input.Released.Primary",
    ];
    let mut log = Vec::new();
    for _ in 0..60 {
        for _ in 0..rng.range_u32(0..3) {
            let e = pawns[rng.range_u32(0..3) as usize];
            let a = id(&w, names[rng.range_u32(0..4) as usize]);
            match rng.range_u32(0..4) {
                0 => {
                    cancel_ability(&mut w, e, a);
                }
                1 => {
                    let t = tag(&w, signals[rng.range_u32(0..3) as usize]);
                    w.send_event(AbilitySignal { owner: e, tag: t });
                }
                _ => {
                    let target = pawns[rng.range_u32(0..3) as usize];
                    let r = try_activate(&mut w, e, a, Some(target));
                    log.push(format!("{e:?} {a:?} {r:?}"));
                }
            }
        }
        w.run_fixed_ticks(1);
        for ev in w.read_events::<AbilityEnded>() {
            log.push(format!("{ev:?}"));
        }
    }
    let state = pawns
        .iter()
        .map(|&e| {
            format!(
                "{:?} {:?} {:?}",
                w.get::<AbilitySystem>(e),
                w.get::<AttributeSet>(e),
                w.get::<TagSet>(e)
            )
        })
        .collect();
    (log, state)
}

#[test]
fn seeded_runs_are_the_same_twice() {
    let runs: u64 = std::env::var("EUC_GAME18_RUNS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(500);
    let mut activations = 0;
    for seed in 0..runs {
        let a = scenario(seed);
        let b = scenario(seed);
        assert_eq!(a, b, "seed {seed}");
        activations += a.0.iter().filter(|l| l.contains("Ok(")).count();
    }
    assert!(
        activations > runs as usize,
        "the runs activated too little: {activations}"
    );
}

#[test]
fn restoring_the_components_mid_ability_replays_the_same() {
    let mut w = world();
    let e = granted(&mut w, &["fireball", "slash", "sprint"]);
    add_tag(&mut w, e, "State.Armed");
    let target = pawn(&mut w);
    let fireball = id(&w, "fireball");
    let slash = id(&w, "slash");
    try_activate(&mut w, e, fireball, Some(target)).unwrap();
    try_activate(&mut w, e, slash, Some(target)).unwrap();
    w.run_fixed_ticks(2);

    let save = |w: &World| {
        (
            w.get::<AbilitySystem>(e).cloned(),
            [e, target].map(|x| w.get::<ActiveEffects>(x).cloned()),
            [e, target].map(|x| w.get::<AttributeSet>(x).cloned()),
            [e, target].map(|x| w.get::<TagSet>(x).cloned()),
            *w.resource::<GameplayClock>().unwrap(),
        )
    };
    let snapshot = save(&w);
    let run = |w: &mut World| {
        let mut out = Vec::new();
        for _ in 0..15 {
            w.run_fixed_ticks(1);
            out.push(save(w));
        }
        out
    };
    let first = run(&mut w);
    // Restore exactly those components and the clock.
    let (sys, effects, sets, tags, clock) = snapshot;
    w.insert(e, sys.unwrap()).unwrap();
    for (i, x) in [e, target].into_iter().enumerate() {
        match effects[i].clone() {
            Some(a) => w.insert(x, a).unwrap(),
            None => {
                let _ = w.remove::<ActiveEffects>(x);
            }
        }
        w.insert(x, sets[i].clone().unwrap()).unwrap();
        w.insert(x, tags[i].clone().unwrap()).unwrap();
    }
    w.insert_resource(clock);
    let second = run(&mut w);
    assert_eq!(first, second);
}

#[test]
fn the_validator_cross_checks_abilities_effects_tags_and_items() {
    let files = [
        (
            "content/tags.ron",
            r#"(tags: ["State.Casting", "Cooldown.Zap"])"#,
        ),
        (
            "content/cost.effect.ron",
            r#"(name: "cost", duration: Instant, modifiers: [(attribute: "mana", op: Add, magnitude: -5.0)])"#,
        ),
        (
            "content/cd.effect.ron",
            r#"(name: "cd", duration: Duration(secs: 1.0), granted_tags: ["Cooldown.Zap"])"#,
        ),
        (
            "content/zap.ability.ron",
            r#"(id: "zap", cost: Some("cost"), cooldown: Some("cd"), granted_tags_while_active: ["State.Casting"])"#,
        ),
        // The cooldown is not a Duration effect.
        (
            "content/bad_cd.ability.ron",
            r#"(id: "bad_cd", cooldown: Some("cost"))"#,
        ),
        // A tag the table does not have.
        (
            "content/bad_tag.ability.ron",
            r#"(id: "bad_tag", tasks: [WaitSignal(tag: "Input.Nope")])"#,
        ),
        (
            "content/aimed.ability.ron",
            r#"(id: "aimed", tasks: [TraceTarget(reach_m: 9.0, required_tags: ["State.Casting"])])"#,
        ),
        (
            "content/bad_trace.ability.ron",
            r#"(id: "bad_trace", tasks: [TraceTarget(reach_m: 9.0, blocked_by_tags: ["No.Such"])])"#,
        ),
        // Defined twice.
        ("content/zap2.ability.ron", r#"(id: "zap")"#),
        (
            "content/wand.item.ron",
            r#"(id: "wand", name: 1, max_stack: 1, use_ability: Some("zap"))"#,
        ),
        (
            "content/scroll.item.ron",
            r#"(id: "scroll", name: 2, max_stack: 1, use_ability: Some("missing"))"#,
        ),
    ];
    let paths: Vec<String> = files.iter().map(|(p, _)| p.to_string()).collect();
    let (findings, checked) = validate_gameplay_assets(&paths, |p| {
        Ok(files.iter().find(|(f, _)| *f == p).unwrap().1.to_string())
    });
    assert_eq!(checked, files.len());
    let mut bad: Vec<&str> = findings.iter().map(|f| f.path.as_str()).collect();
    bad.sort();
    assert_eq!(
        bad,
        [
            "content/bad_cd.ability.ron",
            "content/bad_tag.ability.ron",
            "content/bad_trace.ability.ron",
            "content/scroll.item.ron",
            "content/zap2.ability.ron",
        ],
        "{findings:#?}"
    );
}

/// Without a tag table the tags are those that the files name, a trace's too.
#[test]
fn the_validator_takes_the_tags_of_a_trace_without_a_table() {
    let trace = r#"(id: "aimed", tasks: [TraceTarget(
        reach_m: 9.0, required_tags: ["Team.Friend"], blocked_by_tags: ["State.Dead"])])"#;
    let paths = ["content/aimed.ability.ron".to_string()];
    let (findings, checked) = validate_gameplay_assets(&paths, |_| Ok(trace.into()));
    assert_eq!((findings.len(), checked), (0, 1), "{findings:#?}");
}
