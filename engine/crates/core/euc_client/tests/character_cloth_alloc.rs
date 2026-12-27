//! A tick of garments allocates the same however many there are (CHAR-41). Its own test binary
//! without libtest's harness, so nothing else allocates on another thread while the counting
//! allocator counts.

mod cape;

use std::sync::Arc;

use cape::{at, cape_desc, capsules, graph, skeleton, Figure};
use euc_animation::{AnimGraphInstance, Pose};
use euc_char_render::SkinnedCharacter;
use euc_client::{
    install_character_cloth, wear_garment, CharacterClothStats, ClothBody, ClothQualityFeed,
};
use euc_ecs::{World, WorldDesc};
use euc_memory::CountingAllocator;
use euc_physics::{SimJobs, WorldTransform};
use euc_weather::WindField;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const TICKS: u64 = 30;

/// Allocations of [`TICKS`] warm ticks of `characters` garments, in a world that runs nothing
/// else.
fn ticks(figure: &Figure, characters: u32) -> u64 {
    let mut world = World::new(WorldDesc::default());
    // No workers: the steps run on this thread, where they are counted.
    world.insert_resource(SimJobs::new(0));
    world.insert_resource(WindField::default());
    let feed = ClothQualityFeed::default();
    install_character_cloth(&mut world, &figure.characters, &feed);
    let graph = graph();
    for i in 0..characters {
        let e = world.spawn();
        let p = at(f64::from(i), 0.0, 0.0);
        world.insert(e, WorldTransform::at(p)).unwrap();
        let instance = AnimGraphInstance::new(Arc::clone(&graph));
        world.insert(e, instance).unwrap();
        world.insert(e, Pose::rest(&skeleton())).unwrap();
        let character = SkinnedCharacter::new(figure.mesh, figure.material);
        world.insert(e, character).unwrap();
        let desc = cape_desc(&figure.part);
        let body = ClothBody::new(capsules());
        wear_garment(&mut world, e, &figure.part, &desc, body).unwrap();
    }
    for _ in 0..10 {
        world.run_schedule();
    }
    let ((), counted) = GLOBAL.measure(|| {
        for _ in 0..TICKS {
            world.run_schedule();
        }
    });
    let stats = world.resource::<CharacterClothStats>().unwrap();
    assert_eq!(stats.stepped, characters, "{stats:?}");
    counted
}

/// Allocations of as many ticks of a world that runs nothing.
fn empty() -> u64 {
    let mut world = World::new(WorldDesc::default());
    let run = |world: &mut World| (0..TICKS).for_each(|_| world.run_schedule());
    run(&mut world);
    GLOBAL.measure(|| run(&mut world)).1
}

fn main() {
    let Some(figure) = Figure::new() else { return };
    let (none, one, sixteen) = (empty(), ticks(&figure, 1), ticks(&figure, 16));
    println!(
        "{TICKS} ticks: {none} allocations with no system, {one} with 1 garment, {sixteen} with 16"
    );
    assert_eq!(one, sixteen);
    assert!(one - none <= 4 * TICKS);
}
