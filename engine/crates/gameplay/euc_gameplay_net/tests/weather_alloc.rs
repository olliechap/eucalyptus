//! WTHR-06: a quiet tick allocates nothing for the weather, on the server and on a client. The
//! schedule itself allocates a fixed amount each run, so each count is compared with the same
//! number of runs of a world whose one system does nothing.
//!
//! Its own test binary without libtest's harness, so nothing else allocates on another thread
//! while the counting allocator counts.

#[path = "common/skies.rs"]
mod skies;

use euc_ecs::{SystemDesc, World, WorldDesc};
use euc_gameplay_net::{
    NetSide, NetWeatherAuthored, NetWeatherClock, NetWeatherRegions, WeatherSync,
};
use euc_memory::CountingAllocator;
use euc_weather::WorldClock;
use skies::*;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

/// Ten seconds: ten turns among them, which write in place.
const TICKS: u32 = 600;

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

/// The allocations of `TICKS` runs of `world`'s schedule, the weather's tick between them left
/// out.
fn count(world: &mut World) -> u64 {
    let mut total = 0;
    for _ in 0..TICKS {
        euc_weather::tick_weather(world, TICK_S);
        let before = allocations();
        world.run_schedule();
        total += allocations() - before;
    }
    total
}

fn schedule_alone() -> u64 {
    let mut world = World::new(WorldDesc::default());
    let desc = SystemDesc {
        name: "test.nothing",
        reads: &[],
        writes: &[],
    };
    world.add_system_with(desc, |_: &mut World| {});
    world.run_schedule();
    world.run_schedule();
    count(&mut world)
}

fn main() {
    nothing_is_allocated_in_a_quiet_tick();
    println!("nothing_is_allocated_in_a_quiet_tick ... ok");
}

fn nothing_is_allocated_in_a_quiet_tick() {
    let base = schedule_alone();
    assert_eq!(base, schedule_alone(), "the schedule's own count is steady");

    let clock = WorldClock::at(0, 120, 12.0);
    let (mut server, _) = world(NetSide::Server, clock, Some(grid_of(16, 12)), 1);
    // Warm: every region has had its turn.
    for _ in 0..2_400 {
        tick(&mut server);
    }
    assert_eq!(count(&mut server) - base, 0, "the server");

    let (mut client, _) = world(
        NetSide::Client,
        WorldClock::default(),
        Some(grid_of(16, 12)),
        1,
    );
    let source = client.spawn();
    let clock = *server
        .query::<&NetWeatherClock>()
        .iter(&server)
        .next()
        .unwrap();
    let authored = *server
        .query::<&NetWeatherAuthored>()
        .iter(&server)
        .next()
        .unwrap();
    let regions: Vec<NetWeatherRegions> = server
        .query::<&NetWeatherRegions>()
        .iter(&server)
        .copied()
        .collect();
    client.insert(source, clock).unwrap();
    client.insert(source, authored).unwrap();
    for net in regions {
        let entity = client.spawn();
        client.insert(entity, net).unwrap();
    }
    for _ in 0..60 {
        tick(&mut client);
    }
    assert_eq!(sync(&client), WeatherSync::Following);
    assert_eq!(count(&mut client) - base, 0, "a client");
}
