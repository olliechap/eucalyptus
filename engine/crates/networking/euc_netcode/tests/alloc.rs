//! NETC-13: a steady decay of the visual offsets allocates nothing, and it inserts and removes
//! no component, so no entity changes archetype while an offset eases. NETC-05: neither does
//! drawing remote entities from their interpolation buffers once each has been drawn. Its own test binary
//! without libtest's harness, so nothing else allocates on another thread while the counting
//! allocator counts.

use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{Quat, Vec3};
use euc_memory::CountingAllocator;
use euc_netcode::{NetVisualOffset, PressViews, VisualDecay};
use euc_physics::VisualOffset;

mod interp_fixture;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

fn main() {
    let mut world = World::new(WorldDesc::default());
    let entities: Vec<Entity> = (0..64)
        .map(|i| {
            let e = world.spawn();
            let offset = NetVisualOffset {
                // Half the entities start settled.
                translation: Vec3::new((i % 2) as f32 * 0.4, 0.0, 0.0),
                rotation: if i % 4 == 1 {
                    Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.2)
                } else {
                    Quat::IDENTITY
                },
                ..NetVisualOffset::default()
            };
            world.insert(e, offset).unwrap();
            world.insert(e, VisualOffset::default()).unwrap();
            e
        })
        .collect();
    let mut decay = VisualDecay::new();
    // The first run builds the query.
    decay.run(&mut world, 1.0 / 60.0);
    let archetypes = world.archetype_count();
    let before = allocations();
    for _ in 0..600 {
        decay.run(&mut world, 1.0 / 60.0);
    }
    let allocated = allocations() - before;
    assert_eq!(allocated, 0, "a steady decay allocated {allocated} times");
    assert_eq!(world.archetype_count(), archetypes);
    for e in entities {
        let net = world.get::<NetVisualOffset>(e).unwrap();
        assert!(net.is_settled(), "ten seconds settle every offset");
        assert_eq!(world.get::<VisualOffset>(e), Some(&VisualOffset::default()));
    }
    println!("netcode alloc: a steady visual decay allocates nothing");

    // NETC-05: drawing remote entities from full buffers, with a state for each every frame.
    let mut f = interp_fixture::Fixture::new(64);
    let archetypes = f.world.archetype_count();
    let before = allocations();
    for _ in 0..600 {
        f.frame();
    }
    let allocated = allocations() - before;
    assert_eq!(
        allocated, 0,
        "steady interpolation allocated {allocated} times"
    );
    assert_eq!(f.world.archetype_count(), archetypes);
    println!("netcode alloc: steady interpolation allocates nothing");

    // NETC-18: a press every frame, stamped and taken as the view of the tick, with every remote
    // entity posed at it for the tick's prediction and put back.
    f.world.insert_resource(PressViews::default());
    let press = |f: &mut interp_fixture::Fixture| {
        f.frame();
        let presses = f.world.resource_mut::<PressViews>().unwrap();
        presses.record(0);
        let at = presses.drawn_tick().unwrap() - 0.75;
        f.client.begin_press_view(&mut f.world, at);
        assert_eq!(f.client.press_posed(), 64);
        f.client.end_press_view(&mut f.world);
        assert_eq!(f.client.press_posed(), 0);
    };
    // The first builds the queries and the reused lists.
    press(&mut f);
    let archetypes = f.world.archetype_count();
    let before = allocations();
    for _ in 0..600 {
        press(&mut f);
    }
    let allocated = allocations() - before;
    assert_eq!(allocated, 0, "press views allocated {allocated} times");
    assert_eq!(f.world.archetype_count(), archetypes);
    println!("netcode alloc: a press view each tick allocates nothing");
}
