//! Effects: instant, duration, infinite and periodic effects, stacking and tag rules (GAME-05).

use euc_ecs::{Entity, World, WorldDesc};
use euc_gameplay::*;

const SET: &str = r#"(
    name: "character",
    attributes: [
        (name: "health", default: 100.0, min: Some(0.0), max: Some(200.0)),
        (name: "speed", default: 1.0),
    ],
)"#;

const TAGS: &[&str] = &["State.Burning", "State.Hasted", "State.Immune", "State.Wet"];

fn world() -> (World, Entity) {
    let mut world = World::new(WorldDesc::default());
    let table = TagTable {
        tags: TAGS.iter().map(|t| t.to_string()).collect(),
        redirects: Vec::new(),
    };
    world.insert_resource(TagRegistry::from_table(&table).unwrap());
    CombatPlugin.install(&mut world);
    let e = world.spawn();
    let def = AttributeSetDef::from_ron(SET).unwrap();
    world.insert(e, AttributeSet::new(&def)).unwrap();
    world.insert(e, TagSet::new()).unwrap();
    (world, e)
}

fn add(world: &mut World, ron: &str) -> EffectId {
    let effect = GameplayEffect::from_ron(ron).unwrap();
    let tags = world.resource::<TagRegistry>().unwrap().clone();
    world
        .resource_mut::<EffectLibrary>()
        .unwrap()
        .add(effect, &tags)
        .unwrap()
}

fn current(world: &World, e: Entity, name: &str) -> f32 {
    world.get::<AttributeSet>(e).unwrap().current(name).unwrap()
}

fn has(world: &World, e: Entity, tag: &str) -> bool {
    let id = world.resource::<TagRegistry>().unwrap().get(tag).unwrap();
    world.get::<TagSet>(e).unwrap().has(id)
}

const HEAL: &str = r#"(name: "heal", duration: Instant,
    modifiers: [(attribute: "health", op: Add, magnitude: 25.0)])"#;
const HASTE: &str = r#"(name: "haste", duration: Duration(secs: 0.5),
    modifiers: [(attribute: "speed", op: Multiply, magnitude: 1.5)],
    granted_tags: ["State.Hasted"])"#;
const BURN: &str = r#"(name: "burn", duration: Periodic(period_secs: 0.25, duration_secs: Some(1.0)),
    modifiers: [(attribute: "health", op: Add, magnitude: -5.0)],
    granted_tags: ["State.Burning"], blocked_by_tags: ["State.Immune", "State.Wet"])"#;

#[test]
fn instant_effect_changes_the_base_once() {
    let (mut w, e) = world();
    let heal = add(&mut w, HEAL);
    assert_eq!(
        apply_effect(&mut w, e, heal, EffectContext::default()).unwrap(),
        None
    );
    let set = w.get::<AttributeSet>(e).unwrap();
    let health = set.get(set.id("health").unwrap()).unwrap();
    assert_eq!((health.base, health.current), (125.0, 125.0));
    w.run_fixed_ticks(10);
    assert_eq!(current(&w, e, "health"), 125.0);
    assert!(w.get::<ActiveEffects>(e).is_none_or(|a| a.is_empty()));
}

#[test]
fn duration_effect_expires_on_its_tick() {
    let (mut w, e) = world();
    let haste = add(&mut w, HASTE);
    let handle = apply_effect(&mut w, e, haste, EffectContext::default())
        .unwrap()
        .unwrap();
    assert_eq!(current(&w, e, "speed"), 1.5);
    assert!(has(&w, e, "State.Hasted"));
    // 0.5 s at 60 Hz is 30 ticks: on for 29, gone on the 30th.
    w.run_fixed_ticks(29);
    assert_eq!(current(&w, e, "speed"), 1.5);
    assert!(w.get::<ActiveEffects>(e).unwrap().get(handle).is_some());
    w.run_fixed_ticks(1);
    assert_eq!(current(&w, e, "speed"), 1.0);
    assert!(!has(&w, e, "State.Hasted"));
    assert!(w.get::<ActiveEffects>(e).unwrap().is_empty());
    let set = w.get::<AttributeSet>(e).unwrap();
    assert!(set.modifiers().is_empty(), "the modifiers went with it");
}

#[test]
fn periodic_effect_ticks_each_period_then_ends() {
    let (mut w, e) = world();
    let burn = add(&mut w, BURN);
    apply_effect(&mut w, e, burn, EffectContext::default()).unwrap();
    assert!(has(&w, e, "State.Burning"));
    assert_eq!(
        current(&w, e, "health"),
        100.0,
        "nothing until the first period"
    );
    w.run_fixed_ticks(15);
    assert_eq!(current(&w, e, "health"), 95.0);
    w.run_fixed_ticks(45);
    assert_eq!(current(&w, e, "health"), 80.0, "four periods in one second");
    assert!(!has(&w, e, "State.Burning"));
    w.run_fixed_ticks(60);
    assert_eq!(current(&w, e, "health"), 80.0);
}

#[test]
fn blocked_and_required_tags_refuse() {
    let (mut w, e) = world();
    let burn = add(&mut w, BURN);
    let needs_haste = add(
        &mut w,
        r#"(name: "sprint_boost", duration: Infinite,
            modifiers: [(attribute: "speed", op: Add, magnitude: 1.0)],
            required_tags: ["State.Hasted"])"#,
    );
    let wet = w
        .resource::<TagRegistry>()
        .unwrap()
        .get("State.Wet")
        .unwrap();
    let registry = w.resource::<TagRegistry>().unwrap().clone();
    w.get_mut::<TagSet>(e).unwrap().insert(wet, &registry);
    assert!(matches!(
        apply_effect(&mut w, e, burn, EffectContext::default()),
        Err(GameplayError::EffectRefused { .. })
    ));
    assert!(apply_effect(&mut w, e, needs_haste, EffectContext::default()).is_err());
    let haste = add(&mut w, HASTE);
    apply_effect(&mut w, e, haste, EffectContext::default()).unwrap();
    apply_effect(&mut w, e, needs_haste, EffectContext::default()).unwrap();
    assert_eq!(current(&w, e, "speed"), 1.5 * 1.0 + 1.0 * 1.5);
}

#[test]
fn refresh_restarts_the_duration() {
    let (mut w, e) = world();
    let haste = add(&mut w, HASTE);
    let first = apply_effect(&mut w, e, haste, EffectContext::default()).unwrap();
    w.run_fixed_ticks(20);
    let again = apply_effect(&mut w, e, haste, EffectContext::default()).unwrap();
    assert_eq!(first, again, "one instance");
    assert_eq!(current(&w, e, "speed"), 1.5, "not stacked");
    w.run_fixed_ticks(29);
    assert_eq!(current(&w, e, "speed"), 1.5, "the clock restarted");
    w.run_fixed_ticks(1);
    assert_eq!(current(&w, e, "speed"), 1.0);
}

#[test]
fn aggregate_stacks_up_to_its_limit() {
    let (mut w, e) = world();
    let poison = add(
        &mut w,
        r#"(name: "weakness", duration: Infinite,
            modifiers: [(attribute: "health", op: Add, magnitude: -10.0)],
            stacking: Aggregate(max_stacks: 3))"#,
    );
    for _ in 0..5 {
        apply_effect(&mut w, e, poison, EffectContext::default()).unwrap();
    }
    let active = w.get::<ActiveEffects>(e).unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active.iter().next().unwrap().stacks, 3);
    assert_eq!(current(&w, e, "health"), 70.0);
    let handle = active.iter().next().unwrap().handle;
    assert!(remove_effect(&mut w, e, handle));
    assert_eq!(current(&w, e, "health"), 100.0);
    assert!(!remove_effect(&mut w, e, handle), "already gone");
}

#[test]
fn independent_instances_until_the_limit_and_shared_tags_stay() {
    let (mut w, e) = world();
    let slow = add(
        &mut w,
        r#"(name: "slow", duration: Infinite,
            modifiers: [(attribute: "speed", op: Multiply, magnitude: 0.5)],
            granted_tags: ["State.Wet"],
            stacking: Independent(max: 2))"#,
    );
    let a = apply_effect(&mut w, e, slow, EffectContext::default())
        .unwrap()
        .unwrap();
    let b = apply_effect(&mut w, e, slow, EffectContext::default())
        .unwrap()
        .unwrap();
    assert_ne!(a, b);
    assert_eq!(current(&w, e, "speed"), 0.25);
    assert!(apply_effect(&mut w, e, slow, EffectContext::default()).is_err());
    remove_effect(&mut w, e, a);
    assert!(
        has(&w, e, "State.Wet"),
        "the other instance still grants it"
    );
    remove_effect(&mut w, e, b);
    assert!(!has(&w, e, "State.Wet"));
    assert_eq!(current(&w, e, "speed"), 1.0);
}

#[test]
fn context_scale_multiplies_magnitudes() {
    let (mut w, e) = world();
    let heal = add(&mut w, HEAL);
    let ctx = EffectContext {
        instigator: None,
        scale: 2.0,
    };
    apply_effect(&mut w, e, heal, ctx).unwrap();
    assert_eq!(current(&w, e, "health"), 150.0);
}

#[test]
fn effects_are_deterministic_across_entities_and_runs() {
    let run = || {
        let (mut w, first) = world();
        let burn = add(&mut w, BURN);
        let haste = add(&mut w, HASTE);
        let def = AttributeSetDef::from_ron(SET).unwrap();
        let mut all = vec![first];
        for _ in 0..7 {
            let e = w.spawn();
            w.insert(e, AttributeSet::new(&def)).unwrap();
            w.insert(e, TagSet::new()).unwrap();
            all.push(e);
        }
        for (i, e) in all.iter().enumerate() {
            let scale = 1.0 + i as f32 * 0.1;
            let ctx = EffectContext {
                instigator: None,
                scale,
            };
            apply_effect(&mut w, *e, burn, ctx).unwrap();
            if i % 2 == 0 {
                apply_effect(&mut w, *e, haste, ctx).unwrap();
            }
        }
        w.run_fixed_ticks(40);
        all.iter()
            .map(|e| {
                let s = w.get::<AttributeSet>(*e).unwrap();
                (
                    s.current("health").unwrap().to_bits(),
                    s.current("speed").unwrap().to_bits(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(run(), run());
}

#[test]
fn bad_assets_are_refused() {
    assert!(GameplayEffect::from_ron(r#"(name: "x", duration: Duration(secs: 0.0))"#).is_err());
    assert!(GameplayEffect::from_ron(
        r#"(name: "x", duration: Instant, granted_tags: ["State.Wet"])"#
    )
    .is_err());
    assert!(GameplayEffect::from_ron(
        r#"(name: "x", duration: Infinite, stacking: Independent(max: 0))"#
    )
    .is_err());
    let (mut w, _) = world();
    let unknown_tag =
        GameplayEffect::from_ron(r#"(name: "x", duration: Infinite, granted_tags: ["Nope"])"#)
            .unwrap();
    let tags = w.resource::<TagRegistry>().unwrap().clone();
    assert!(w
        .resource_mut::<EffectLibrary>()
        .unwrap()
        .add(unknown_tag, &tags)
        .is_err());
}
