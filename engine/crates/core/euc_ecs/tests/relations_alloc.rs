//! Relations allocate nothing once warm (ECS-13): retargeting a source between two targets that
//! each keep another source edits their `Related<R>` lists in place, and the four reads
//! (`target`, `sources`, `relations_of`, `relations_to`) only borrow. The count runs alone.

use euc_ecs::{ChildOf, DespawnPolicy, Entity, Relation, RelationKind, World, WorldDesc};
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

struct OwnedBy;
impl RelationKind for OwnedBy {
    const NAME: &'static str = "OwnedBy";
    const ON_DESPAWN: DespawnPolicy = DespawnPolicy::Cascade;
}

struct Follows;
impl RelationKind for Follows {
    const NAME: &'static str = "Follows";
    const ON_DESPAWN: DespawnPolicy = DespawnPolicy::Orphan;
}

fn retarget(world: &mut World, mover: Entity, targets: [Entity; 2]) {
    for target in targets {
        world
            .insert(mover, Relation::<OwnedBy>::new(target))
            .unwrap();
    }
}

fn reads(world: &World, mover: Entity, targets: [Entity; 2]) -> usize {
    let mut seen = 0;
    seen += usize::from(world.target::<OwnedBy>(mover).is_some());
    seen += world.sources::<OwnedBy>(targets[0]).len();
    seen += world.relations_of(mover).count();
    seen += world
        .relations_to(targets[0])
        .map(|(_, sources)| sources.len())
        .sum::<usize>();
    seen
}

fn main() {
    let mut world = World::new(WorldDesc::default());
    let targets = [world.spawn(), world.spawn()];
    let keepers = [world.spawn(), world.spawn()];
    let mover = world.spawn();
    for (keeper, target) in keepers.iter().zip(targets) {
        world
            .insert(*keeper, Relation::<OwnedBy>::new(target))
            .unwrap();
    }
    world
        .insert(mover, Relation::<Follows>::new(targets[0]))
        .unwrap();
    world.insert(mover, ChildOf(targets[1])).unwrap();
    // Warm: both lists have held the mover once.
    retarget(&mut world, mover, targets);
    std::hint::black_box(reads(&world, mover, targets));

    let before = GLOBAL.report();
    for _ in 0..100 {
        retarget(&mut world, mover, targets);
    }
    let retargets = GLOBAL.report().allocations - before.allocations;
    let before = GLOBAL.report();
    let seen = std::hint::black_box(reads(&world, mover, targets));
    let read = GLOBAL.report().allocations - before.allocations;
    assert_eq!(retargets, 0, "a warm retarget allocated {retargets} times");
    assert_eq!(read, 0, "the reads allocated {read} times");
    assert_eq!(world.target::<OwnedBy>(mover), Some(targets[1]));
    println!("relations_alloc: ok, 200 retargets and {seen} reads, 0 allocations");
}
