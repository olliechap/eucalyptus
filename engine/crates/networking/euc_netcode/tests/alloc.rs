//! NETC-13: a steady decay of the visual offsets allocates nothing, and it inserts and removes
//! no component, so no entity changes archetype while an offset eases. NETC-05: neither does
//! drawing remote entities from their interpolation buffers once each has been drawn. Its own test binary
//! without libtest's harness, so nothing else allocates on another thread while the counting
//! allocator counts.

use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{Quat, Vec3};
use euc_memory::CountingAllocator;
use euc_netcode::{NetCapture, NetVisualOffset, PressViews, VisualDecay};
use euc_physics::VisualOffset;

mod interp_fixture;
// NETC-45: the prediction scene, for its stall. Its tests are not built here.
#[allow(dead_code, unused_imports)]
#[path = "prediction.rs"]
mod prediction;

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

    // NETC-46: every entity extrapolating every frame, each run-on swept against the static
    // floor up to the frame's budget and the rest held: the sweeps' shapes are built once.
    let mut x = interp_fixture::Fixture::extrapolating(64);
    let archetypes = x.world.archetype_count();
    let before = allocations();
    for _ in 0..600 {
        x.frame();
    }
    let allocated = allocations() - before;
    assert_eq!(allocated, 0, "extrapolating allocated {allocated} times");
    assert_eq!(x.world.archetype_count(), archetypes);
    println!("netcode alloc: extrapolation and its sweeps allocate nothing");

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

    // NETC-08: recording each tick into the capture ring, with the reconcile counts and the
    // predicted and server states the client holds, and an encoded frame.
    let mut capture = NetCapture::new(10, 60, 0, vec!["fixture"]);
    let record = |capture: &mut NetCapture, f: &mut interp_fixture::Fixture, tick: u64| {
        f.frame();
        capture.record(tick, false, |w| {
            w.f32(1.0);
            w.f32(1.0);
            w.f32(0.0);
            w.f64(tick as f64);
            w.encoded(|b| b.write_bits(tick, 32));
            f.client.capture_tick(&f.world, tick, w);
        });
    };
    record(&mut capture, &mut f, 0);
    let before = allocations();
    for tick in 1..=1200 {
        record(&mut capture, &mut f, tick);
    }
    let allocated = allocations() - before;
    assert_eq!(
        allocated, 0,
        "recording a capture allocated {allocated} times"
    );
    assert_eq!(capture.stats().recorded, 1201);
    assert_eq!(capture.len(), 600, "the ring holds ten seconds");
    // With the length at 0 nothing is recorded, and nothing allocates.
    capture.set_seconds(0);
    let before = allocations();
    for tick in 0..600 {
        record(&mut capture, &mut f, tick);
    }
    assert_eq!(allocations() - before, 0);
    assert!(capture.is_empty());
    println!("netcode alloc: recording a capture allocates nothing");

    // NETC-45: a reconcile that only skips server states older than the ring, after a stall,
    // allocates nothing for the skip: no more than the fewest of a reconcile that compares
    // inside the history and corrects nothing. That baseline (one today) is reconcile's own,
    // from before NETC-45.
    let (reconciles, skip, plain) = prediction::skip_allocations(allocations);
    assert!(reconciles >= 2, "{reconciles} skip-only reconciles");
    assert!(plain < u64::MAX, "no plain reconcile was counted");
    assert!(
        skip <= plain,
        "a skip-only reconcile allocated {skip} times, a plain one {plain}"
    );
    println!(
        "netcode alloc: {reconciles} reconciles that skip old states allocate nothing for the skip ({skip} each, as a plain reconcile)"
    );
}
