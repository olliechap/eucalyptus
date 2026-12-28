//! GAME-18: in steady state, with abilities only waiting (on ticks and on signals, one after a trace), the
//! `gameplay.abilities` runner allocates nothing. Its own test binary without libtest's harness,
//! so nothing else allocates on another thread while the counting allocator counts.

use euc_ecs::{Entity, World, WorldDesc};
use euc_gameplay::*;
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const OWNERS: usize = 64;

fn main() {
    let mut world = World::new(WorldDesc::default());
    let table = TagTable {
        tags: vec!["Input.Released".into(), "State.Channeling".into()],
        redirects: Vec::new(),
    };
    world.insert_resource(TagRegistry::from_table(&table).unwrap());
    world.insert_resource(EffectLibrary::new());
    world.insert_resource(GameplayClock::default());
    let defs = vec![
        AbilityDef::from_ron(
            r#"(id: "channel", granted_tags_while_active: ["State.Channeling"],
                tasks: [TraceTarget(reach_m: 9.0, on_miss: Keep), WaitSecs(secs: 100.0)])"#,
        )
        .unwrap(),
        AbilityDef::from_ron(
            r#"(id: "hold", tasks: [WaitSignal(tag: "Input.Released", timeout_secs: Some(100.0))])"#,
        )
        .unwrap(),
        AbilityDef::from_ron(r#"(id: "guard", tasks: [WaitSignal(tag: "Input.Released")])"#)
            .unwrap(),
    ];
    install_abilities(&mut world, defs).unwrap();
    let library = world.resource::<AbilityLibrary>().unwrap().clone();
    let set = AttributeSetDef::from_ron(r#"(name: "s", attributes: [(name: "hp", default: 1.0)])"#)
        .unwrap();
    let owners: Vec<Entity> = (0..OWNERS)
        .map(|_| {
            let e = world.spawn();
            world.insert(e, AttributeSet::new(&set)).unwrap();
            world.insert(e, TagSet::new()).unwrap();
            for name in ["channel", "hold", "guard"] {
                let a = library.id(name).unwrap();
                grant_ability(&mut world, e, a).unwrap();
                try_activate(&mut world, e, a, None).unwrap();
            }
            e
        })
        .collect();
    let mut runner = AbilityRunner::new();
    // Two runs: the query exists and the scratch lists have their room.
    runner.run(&mut world);
    runner.run(&mut world);

    let before = GLOBAL.report().allocations;
    for _ in 0..120 {
        runner.run(&mut world);
    }
    let allocated = GLOBAL.report().allocations - before;
    assert_eq!(allocated, 0, "a steady abilities tick allocated");
    assert!(owners
        .iter()
        .all(|e| world.get::<AbilitySystem>(*e).unwrap().active().len() == 3));
    println!("GAME-18: 120 abilities ticks over {OWNERS} owners with 3 waiting abilities each allocated nothing");
}
