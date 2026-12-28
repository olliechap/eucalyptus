//! WTHR-06: everybody in a networked game is under the server's sky, those who join late too.
//!
//! The scene is `common/skies.rs`. The bench: `cargo test --release -p euc_gameplay_net --test
//! weather -- --ignored --nocapture`.

#[path = "common/skies.rs"]
mod skies;

use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use euc_ecs::{Component, World};
use euc_gameplay_net::{
    AuthoredState, NetSide, NetWeatherAuthored, NetWeatherClock, NetWeatherRegions, WeatherSync,
    MAX_NET_OVERRIDES, REGIONS_PER_ENTITY,
};
use euc_math::{DVec3, Rng, StreamId, Vec3, WorldPos};
use euc_replication::{
    ReplayDesc, ReplayReader, ReplaySource, ReplicationChannels, ReplicationClient, WhenBehind,
};
use euc_transport::{BitReader, BitWriter, NetCodec};
use euc_weather::{
    FrontKind, FrontState, OverrideId, RegionId, SurfaceSample, WeatherFront, WeatherGrid,
    WeatherKind, WeatherOverride, WeatherState, WorldClock, DEFAULT_CELL_M, MAX_FRONTS,
    MAX_TIME_SCALE, RANK_CINEMATIC, RANK_MATCH, RANK_MISSION, RANK_SIM,
};
use skies::*;

const SEED: u64 = 12;

fn noon() -> WorldClock {
    WorldClock::at(0, 120, 12.0)
}

/// The fastest clock: a game day a real minute, 24 game seconds a tick.
fn fast() -> WorldClock {
    let mut clock = noon();
    clock.set_time_scale(MAX_TIME_SCALE);
    clock
}

fn storm() -> WeatherState {
    WeatherState::of_kind(WeatherKind::Storm, 0.8, 12.0, 0.6)
}

fn front(x: f64, speed: f32) -> WeatherFront {
    WeatherFront::new(
        FrontKind::StormCell,
        WorldPos(DVec3::new(x, 0.0, 100.0)),
        Vec3::new(speed, 0.0, 0.5),
        5_000.0,
    )
}

/// Every component of a type in `world`, in entity order.
fn every<T: Component + Copy>(world: &mut World) -> Vec<T> {
    let mut all: Vec<_> = world
        .query::<(euc_ecs::Entity, &T)>()
        .iter(world)
        .map(|(e, net)| (e.to_bits(), *net))
        .collect();
    all.sort_unstable_by_key(|(e, _)| *e);
    all.into_iter().map(|(_, net)| net).collect()
}

fn bytes_of<T: NetCodec>(net: &T) -> Vec<u8> {
    let mut buf = vec![0u8; T::MAX_BITS as usize / 8 + 8];
    let mut w = BitWriter::new(&mut buf);
    net.encode(&mut w).unwrap();
    let len = w.finish();
    buf.truncate(len);
    buf
}

#[test]
fn a_late_joiner_has_the_servers_weather() {
    let mut s = Session::new(fast(), Some(grid_of(16, SEED)));
    // Six game days before anybody comes.
    s.alone(6 * 3_600);
    let i = s.join(Some(grid_of(16, SEED)), None);
    s.until(i, WeatherSync::Following, 120);
    assert_eq!(s.off(i), None);
    // A client that draws its own weather at that time has another.
    let mut own = grid_of(16, SEED);
    own.update(clock(&s.world), &Default::default());
    let kinds = |grid: &WeatherGrid| -> Vec<_> {
        (0..256)
            .map(|r| grid.region_chain(RegionId(r)).unwrap().to.kind)
            .collect()
    };
    assert_ne!(kinds(&own), kinds(grid(&s.world)));
    // Two days on.
    for _ in 0..8 {
        s.run(900);
        assert_eq!(s.off(i), None);
    }
}

#[test]
fn regions_go_on_alike_without_messages() {
    let mut s = Session::new(fast(), Some(grid_of(4, SEED)));
    let i = s.join(Some(grid_of(4, SEED)), None);
    s.until(i, WeatherSync::Following, 120);
    // Nothing is sent from here on: each world ticks alone.
    let decisions = |world: &World| {
        let least = (0..16).map(|r| grid(world).region_chain(RegionId(r)).unwrap().decisions);
        least.min().unwrap()
    };
    let mut ticks = 0;
    while decisions(&s.world) < 100 {
        tick_weather(&mut s.world);
        tick_weather(&mut s.clients[i].world);
        ticks += 1;
        assert!(ticks < 200_000, "100 decisions a region never came");
        if ticks % 2_000 == 0 {
            assert_eq!(s.off(i), None, "after {ticks} ticks");
        }
    }
    assert_eq!(s.off(i), None);
}

fn tick_weather(world: &mut World) {
    euc_weather::tick_weather(world, TICK_S);
}

#[test]
fn what_is_set_by_hand_arrives() {
    for seed in 1..=3 {
        let mut s = Session::new(noon(), Some(grid_of(16, SEED)));
        let i = s.join(Some(grid_of(16, SEED)), Some(bad_link(seed, 0.05)));
        s.until(i, WeatherSync::Following, 600);
        assert_eq!(s.off(i), None);

        // Far from the region whose turn it is, so that only the change itself can carry it.
        let region = RegionId(200);
        grid_mut(&mut s.world).set_region(region, storm());
        s.run(60);
        assert_eq!(s.off(i), None, "a region set by hand");

        let id = grid_mut(&mut s.world)
            .spawn_front(front(-9_000.0, 8.0))
            .unwrap();
        s.run(60);
        assert_eq!(s.off(i), None, "a front");
        assert!(grid(&s.clients[i].world).front(id).is_some());

        // An override of each rank: the highest shows.
        let mut pushed = Vec::new();
        for (n, rank) in [RANK_SIM, RANK_MATCH, RANK_MISSION, RANK_CINEMATIC]
            .into_iter()
            .enumerate()
        {
            let state = WeatherState::of_kind(WeatherKind::ALL[n], 0.5, 5.0, 0.4);
            let over = if n % 2 == 0 {
                WeatherOverride::world(rank, state)
            } else {
                WeatherOverride::region(rank, region, state)
            };
            pushed.push(grid_mut(&mut s.world).push_override(over));
            s.run(60);
            assert_eq!(s.off(i), None, "an override of rank {rank}");
            let shown = grid(&s.clients[i].world).region_state(region).unwrap();
            assert_eq!(shown, state.cleaned());
        }
        for id in pushed {
            grid_mut(&mut s.world).pop_override(id);
        }

        // A hold keeps the region's decision waiting; its pop lets it come at once.
        let hold = grid_mut(&mut s.world)
            .push_override(WeatherOverride::region(RANK_MISSION, region, storm()).holding());
        let due = grid(&s.world).region_chain(region).unwrap().next_decision_s;
        while clock(&s.world).seconds() < due + 600.0 {
            s.step();
        }
        s.run(60);
        assert_eq!(s.off(i), None, "under a hold");
        let before = grid(&s.world).region_chain(region).unwrap().decisions;
        grid_mut(&mut s.world).pop_override(hold);
        s.run(60);
        assert!(grid(&s.world).region_chain(region).unwrap().decisions > before);
        assert_eq!(s.off(i), None, "after its pop");

        grid_mut(&mut s.world).despawn_front(id);
        s.run(60);
        assert_eq!(grid(&s.clients[i].world).fronts().count(), 0);
        assert_eq!(s.off(i), None);
    }
}

#[test]
fn a_joiner_under_a_hold_waits_with_it() {
    let mut s = Session::new(fast(), Some(grid_of(4, SEED)));
    s.alone(60);
    let region = RegionId(5);
    let hold = grid_mut(&mut s.world)
        .push_override(WeatherOverride::region(RANK_MISSION, region, storm()).holding());
    let held = grid(&s.world).region_chain(region).unwrap();
    // Its decision is two hours overdue when the client joins.
    while clock(&s.world).seconds() < held.next_decision_s + 7_200.0 {
        s.alone(1);
    }
    let i = s.join(Some(grid_of(4, SEED)), None);
    s.until(i, WeatherSync::Following, 120);
    // Long enough for every region to have its turn again.
    s.run(300);
    let theirs = grid(&s.clients[i].world).region_chain(region).unwrap();
    assert_eq!(
        (theirs.decisions, theirs.next_decision_s),
        (held.decisions, held.next_decision_s)
    );
    assert_eq!(s.off(i), None);
    grid_mut(&mut s.world).pop_override(hold);
    s.run(30);
    assert!(grid(&s.world).region_chain(region).unwrap().decisions > held.decisions);
    assert_eq!(s.off(i), None);
}

/// Copies the server's component `T` to a client that no network joins to it.
fn hand_over<T: Component + Copy>(server: &mut World, client: &mut World, to: &[euc_ecs::Entity]) {
    for (net, entity) in every::<T>(server).into_iter().zip(to) {
        client.insert(*entity, net).unwrap();
    }
}

#[test]
fn a_hold_can_end_just_before_a_decision() {
    let mut s = Session::new(noon(), Some(grid_of(16, SEED)));
    let i = s.join(Some(grid_of(16, SEED)), Some(bad_link(3, 0.0)));
    s.until(i, WeatherSync::Following, 600);
    // Regions whose turn is far off, so that only the end of the hold can mend them.
    for (region, ahead) in [(RegionId(200), 0.0), (RegionId(230), 25.0)] {
        let hold = WeatherOverride::region(RANK_MISSION, region, storm()).holding();
        let hold = grid_mut(&mut s.world).push_override(hold);
        let due = grid(&s.world).region_chain(region).unwrap().next_decision_s;
        assert!(due > clock(&s.world).seconds() + 200.0);
        // Two game seconds a tick: the decision comes in the tick of the pop or the next.
        while clock(&s.world).seconds() + 2.5 < due {
            s.step();
        }
        let before = grid(&s.world).region_chain(region).unwrap().decisions;
        // A client that is a little ahead: less than what is brought in.
        let theirs = clock_mut(&mut s.clients[i].world);
        theirs.set_seconds(theirs.seconds() + ahead);
        grid_mut(&mut s.world).pop_override(hold);
        s.run(40);
        let after = grid(&s.world).region_chain(region).unwrap().decisions;
        assert_eq!(after, before + 1);
        assert_eq!(s.off(i), None, "{region:?}");
    }
}

#[test]
fn the_end_of_a_hold_may_arrive_in_two_parts() {
    // Its end long after the decision came due, and so that it comes due between the two parts.
    let cases = [(true, true), (true, false), (false, true), (false, false)];
    for (chains_first, overdue) in cases {
        let grid_of = || Some(grid_of(4, SEED));
        let (mut server, _) = world(NetSide::Server, fast(), grid_of(), 1);
        let (mut client, _) = world(NetSide::Client, fast(), grid_of(), 1);
        let source = [client.spawn()];
        let regions = [client.spawn(), client.spawn()];
        let region = RegionId(5);
        tick(&mut server);
        let hold = WeatherOverride::region(RANK_MISSION, region, storm()).holding();
        let hold = grid_mut(&mut server).push_override(hold);
        let held = grid(&server).region_chain(region).unwrap();
        let end = held.next_decision_s + if overdue { 40_000.0 } else { -72.0 };
        while clock(&server).seconds() < end {
            tick(&mut server);
        }
        clock_mut(&mut client).set_seconds(clock(&server).seconds());
        hand_over::<NetWeatherClock>(&mut server, &mut client, &source);
        hand_over::<NetWeatherAuthored>(&mut server, &mut client, &source);
        hand_over::<NetWeatherRegions>(&mut server, &mut client, &regions);
        tick(&mut server);
        tick(&mut client);
        assert_eq!(sync(&client), WeatherSync::Following);
        assert_eq!(differ(&server, &client), None);

        // The client is a little ahead, so the decision comes due under a hold that it still has.
        let ahead = clock(&server).seconds() + 24.0;
        clock_mut(&mut client).set_seconds(ahead);
        grid_mut(&mut server).pop_override(hold);
        for part in 0..2 {
            tick(&mut server);
            if chains_first == (part == 0) {
                hand_over::<NetWeatherRegions>(&mut server, &mut client, &regions);
            } else {
                hand_over::<NetWeatherAuthored>(&mut server, &mut client, &source);
            }
            tick(&mut client);
            if part == 0 && !chains_first {
                // It waits for the rest, and does not decide from the chain it had.
                let theirs = grid(&client).region_chain(region).unwrap();
                assert_eq!(theirs.decisions, held.decisions);
            }
        }
        // As soon as both are there.
        let what = format!("chains first: {chains_first}, overdue: {overdue}");
        assert_eq!(differ(&server, &client), None, "{what}");
        let is = grid(&server).region_chain(region).unwrap();
        assert!(is.decisions > held.decisions, "{what}");
    }
}

#[test]
fn a_set_clock_may_arrive_after_the_regions() {
    let grid_of = || Some(grid_of(4, SEED));
    let (mut server, _) = world(NetSide::Server, noon(), grid_of(), 1);
    let (mut client, _) = world(NetSide::Client, noon(), grid_of(), 1);
    let source = [client.spawn()];
    let regions = [client.spawn(), client.spawn()];
    for days in [0.0, 20.0, -3.0] {
        let to = noon().seconds() + 30.0 * DAY_S + days * DAY_S;
        clock_mut(&mut server).set_seconds(to);
        tick(&mut server);
        hand_over::<NetWeatherAuthored>(&mut server, &mut client, &source);
        hand_over::<NetWeatherRegions>(&mut server, &mut client, &regions);
        tick(&mut server);
        tick(&mut client);
        // Its own clock lets go of every chain that belongs to another time.
        hand_over::<NetWeatherClock>(&mut server, &mut client, &source);
        tick(&mut server);
        tick(&mut client);
        assert_eq!(sync(&client), WeatherSync::Following);
        assert_eq!(differ(&server, &client), None, "{days} days");
    }
}

#[test]
fn a_grid_of_the_same_make_is_another_grid() {
    // Each match has a new grid, made alike and changed as often.
    let grid_of_match = |n: usize| {
        let mut grid = grid_of(4, SEED);
        let state = WeatherState::of_kind(WeatherKind::ALL[n], 0.5, 5.0, 0.4);
        grid.push_override(WeatherOverride::region(
            RANK_MATCH,
            RegionId(n as u32),
            state,
        ));
        grid.spawn_front(front(n as f64 * 1_000.0, 1.0)).unwrap();
        grid
    };
    let mut s = Session::new(noon(), Some(grid_of_match(1)));
    let i = s.join(Some(grid_of(4, SEED)), None);
    s.until(i, WeatherSync::Following, 120);
    s.run(20);
    for n in 2..5 {
        s.world.insert_resource(grid_of_match(n));
        s.run(5);
        let authored = |world: &World| -> Vec<_> {
            grid(world)
                .overrides()
                .map(|(id, over)| (id, *over))
                .collect()
        };
        assert_eq!(
            authored(&s.clients[i].world),
            authored(&s.world),
            "match {n}"
        );
        let place = |world: &World| grid(world).fronts().next().unwrap().1.centre.0.x;
        assert!((place(&s.clients[i].world) - place(&s.world)).abs() < 100.0);
        assert_eq!(s.off(i), None, "match {n}");
    }
    let j = s.join(Some(grid_of(4, SEED)), None);
    s.until(j, WeatherSync::Following, 120);
    assert_eq!(s.off(j), None);
}

#[test]
fn fronts_agree() {
    let mut s = Session::new(noon(), Some(grid_of(16, SEED)));
    s.alone(10);
    let grid_of_server = grid_mut(&mut s.world);
    // One with a lifetime of an hour, one that crosses the grid and leaves it.
    let dying = grid_of_server
        .spawn_front(front(-9_000.0, 4.0).with_lifetime(3_600.0))
        .unwrap();
    let crossing = grid_of_server
        .spawn_front(front(4_000.0, 6.0).with_profile(storm()))
        .unwrap();
    // Half way through the first one's life: 1,800 game seconds at 2 a tick.
    s.alone(900);
    let i = s.join(Some(grid_of(16, SEED)), None);
    s.until(i, WeatherSync::Following, 120);
    // The clocks come together first: a front's place is its place at a time.
    s.run(240);
    let mut ends = [0u64; 2];
    let mut theirs = [0u64; 2];
    for at in 0..6_000u64 {
        s.step();
        let apart = clock(&s.world).seconds() - clock(&s.clients[i].world).seconds();
        for (n, id) in [dying, crossing].into_iter().enumerate() {
            let a = grid(&s.world).front(id).copied();
            let b = grid(&s.clients[i].world).front(id).copied();
            if let (Some(a), Some(b)) = (a, b) {
                let x = a.centre.0.x - f64::from(a.velocity_m_s.x) * apart;
                let z = a.centre.0.z - f64::from(a.velocity_m_s.z) * apart;
                assert!((x - b.centre.0.x).abs() < 0.1, "{x} {}", b.centre.0.x);
                assert!((z - b.centre.0.z).abs() < 0.1);
                assert!((f64::from(a.age_s) - apart - f64::from(b.age_s)).abs() < 0.1);
                assert_eq!((a.radius_m, a.profile), (b.radius_m, b.profile));
            }
            if a.is_some() {
                ends[n] = at;
            }
            if b.is_some() {
                theirs[n] = at;
            }
        }
    }
    for n in 0..2 {
        assert!(ends[n] > 0 && ends[n] < 5_990, "front {n} never ended");
        assert!(ends[n].abs_diff(theirs[n]) <= 10, "{ends:?} {theirs:?}");
    }
}

#[test]
fn the_wire_keeps_every_number() {
    let (mut server, _) = world(NetSide::Server, noon(), Some(grid_of(4, SEED)), 1);
    let weather = grid_mut(&mut server);
    // One on the grid, one that has yet to come, one with a profile and a lifetime of its own.
    weather.spawn_front(front(0.0, 0.5)).unwrap();
    weather.spawn_front(front(-30_000.0, 0.5)).unwrap();
    let own = front(500.0, 3.0).with_profile(storm()).with_lifetime(900.0);
    weather.spawn_front(own).unwrap();
    weather.push_override(WeatherOverride::region(RANK_MISSION, RegionId(2), storm()).holding());
    weather.push_override(WeatherOverride::world(-7, storm()));
    weather.set_region(RegionId(1), storm().lerp(&WeatherState::default(), 0.3));
    fn there_and_back<T: NetCodec + std::fmt::Debug>(net: T) -> T {
        let back = T::decode(&mut BitReader::new(&bytes_of(&net))).unwrap();
        assert_eq!(back, net);
        back
    }
    // Long enough for ramps, and for the ground to be wet somewhere.
    for _ in 0..40 {
        for _ in 0..60 {
            tick(&mut server);
        }
        every::<NetWeatherClock>(&mut server)
            .into_iter()
            .for_each(|net| {
                there_and_back(net);
            });
        for net in every::<NetWeatherRegions>(&mut server) {
            there_and_back(net);
        }
        let weather = grid(&server);
        let net = there_and_back(AuthoredState::capture(weather));
        assert_eq!(net.at_s.to_bits(), weather.now_s().to_bits());
        for (sent, front) in net.fronts.iter().zip(weather.front_states()) {
            let sent = FrontState::from(*sent);
            assert_eq!((sent.id, sent.entered), (front.id, front.entered));
            assert_eq!(sent.front.profile, front.front.profile.cleaned());
        }
        for (sent, (id, over)) in net.overrides.iter().zip(weather.overrides()) {
            assert_eq!(<(OverrideId, WeatherOverride)>::from(*sent), (id, *over));
        }
    }
    let entered: Vec<bool> = grid(&server).front_states().map(|f| f.entered).collect();
    assert!(entered.contains(&true) && entered.contains(&false));
}

#[test]
fn the_clock_follows() {
    let mut s = Session::new(noon(), Some(grid_of(4, SEED)));
    let i = s.join(Some(grid_of(4, SEED)), None);
    s.until(i, WeatherSync::Following, 120);
    s.run(300);
    // Real seconds apart.
    let apart = |s: &Session| {
        let (a, b) = (clock(&s.world), clock(&s.clients[i].world));
        (a.seconds() - b.seconds()) / a.effective_time_scale().max(1.0)
    };
    assert!(apart(&s).abs() <= 0.25, "{}", apart(&s));

    clock_mut(&mut s.world).set_time_scale(600.0);
    s.run(10);
    assert_eq!(clock(&s.clients[i].world).time_scale, 600.0);
    clock_mut(&mut s.world).paused = true;
    s.run(10);
    assert!(clock(&s.clients[i].world).paused);
    let stands = clock(&s.clients[i].world).seconds();
    s.run(120);
    assert_eq!(clock(&s.clients[i].world).seconds(), stands);
    clock_mut(&mut s.world).paused = false;
    s.run(200);
    assert!(apart(&s).abs() <= 0.25);

    // Ten hours on, then two days on, then a day back: there within a few ticks, with the
    // server's weather.
    for hours in [10.0, 48.0, 240.0, -24.0] {
        let to = clock(&s.world).seconds() + hours * 3_600.0;
        clock_mut(&mut s.world).set_seconds(to);
        s.run(10);
        assert!(apart(&s).abs() <= 0.25, "{hours} h: {}", apart(&s));
        assert_eq!(s.off(i), None, "{hours} h");
    }

    // Two real seconds off, either way: brought in within three, never backwards.
    for off in [2.0, -2.0] {
        let scale = clock(&s.world).effective_time_scale();
        let client = &mut s.clients[i].world;
        let to = clock(client).seconds() + off * scale;
        clock_mut(client).set_seconds(to);
        let mut last = to;
        let mut most = 0.0f64;
        for _ in 0..240 {
            s.step();
            let now = clock(&s.clients[i].world).seconds();
            assert!(now >= last, "the clock ran backwards");
            most = most.max(now - last);
            last = now;
        }
        assert!(apart(&s).abs() <= 0.25, "{off}: {}", apart(&s));
        // Smoothly: no tick takes more than a few times its own length.
        assert!(most <= 4.0 * scale * TICK_S, "{off}: a step of {most}");
        assert_eq!(s.off(i), None);
    }
}

#[test]
fn a_clock_that_slows_keeps_the_ground() {
    // The client is a moment off, which at the new scale is long.
    for (ahead, link) in [(20.0, None), (-20.0, None), (20.0, Some(bad_link(5, 0.05)))] {
        let mut s = Session::new(noon(), Some(grid_of(4, SEED)));
        let rain = WeatherState::of_kind(WeatherKind::Rain, 0.7, 12.0, 0.6);
        grid_mut(&mut s.world).push_override(WeatherOverride::world(RANK_MATCH, rain));
        grid_mut(&mut s.world).spawn_front(front(0.0, 0.2)).unwrap();
        s.alone(1_800);
        let i = s.join(Some(grid_of(4, SEED)), link);
        s.until(i, WeatherSync::Following, 600);
        // Under a roof it dries, however much it rains.
        s.run(1_800);
        let water = |s: &Session| -> Vec<f32> {
            let wet = |id| {
                wetness(&s.clients[i].world)
                    .region_classes(RegionId(id))
                    .unwrap()[0]
            };
            (0..16).map(|id| wet(id).wetness + wet(id).puddle).collect()
        };
        let before = water(&s);
        let open = wetness(&s.clients[i].world).region(RegionId(0)).unwrap();
        assert!(before
            .iter()
            .all(|w| *w < open.wetness + open.puddle - 0.01));

        let to = clock(&s.world).seconds() + ahead;
        clock_mut(&mut s.clients[i].world).set_seconds(to);
        clock_mut(&mut s.world).set_time_scale(1.0);
        // Two messages.
        s.run(130);
        let apart = clock(&s.world).seconds() - clock(&s.clients[i].world).seconds();
        assert!(apart.abs() <= 0.25, "{ahead}: {apart}");
        assert_eq!(s.off(i), None, "{ahead}");
        let (front, _) = grid(&s.world).fronts().next().unwrap();
        let place = |world: &World| grid(world).front(front).unwrap().centre.0.x;
        let off = place(&s.world) - place(&s.clients[i].world);
        assert!(off.abs() < 1.0, "{ahead}: a front is {off} m off");
        for (was, is) in before.iter().zip(water(&s)) {
            assert!(
                is <= was + 1e-6,
                "{ahead}: the ground under a roof started again"
            );
        }
    }
}

/// Whether every region of `world`'s grid is clear.
fn is_clear(world: &World) -> bool {
    let grid = grid(world);
    let mut all = (0..grid.region_count()).map(|id| grid.region_state(RegionId(id)).unwrap());
    all.all(|state| state.kind == WeatherKind::Clear)
}

#[test]
fn a_client_without_the_servers_weather_is_clear() {
    // Alone, it would have weather of its own.
    let mut own = grid_of(4, SEED);
    own.update(&noon(), &Default::default());
    assert!((0..16).any(|id| own.region_state(RegionId(id)).unwrap().kind != WeatherKind::Clear));
    let (mut client, _) = world(NetSide::Client, noon(), Some(grid_of(4, SEED)), 1);
    for _ in 0..600 {
        tick(&mut client);
        assert_eq!(sync(&client), WeatherSync::Waiting);
        assert!(is_clear(&client));
    }
    // A server without a grid, then with one, then without.
    let mut s = Session::new(noon(), None);
    let i = s.join(Some(grid_of(4, SEED)), None);
    s.until(i, WeatherSync::ClockOnly, 120);
    for _ in 0..100 {
        s.step();
        assert!(is_clear(&s.clients[i].world));
    }
    let mut weather = grid_of(4, SEED);
    weather.push_override(WeatherOverride::world(RANK_MATCH, storm()));
    s.world.insert_resource(weather);
    s.until(i, WeatherSync::Following, 120);
    assert!(!is_clear(&s.clients[i].world));
    s.world.remove_resource::<WeatherGrid>();
    s.until(i, WeatherSync::ClockOnly, 120);
    assert!(is_clear(&s.clients[i].world));
}

#[test]
fn a_grid_put_in_by_a_system_has_the_games_calendar() {
    let calendar = euc_weather::SeasonCalendar {
        blend_days: euc_weather::SeasonCalendar::default().blend_days + 3,
        ..Default::default()
    };
    let (mut server, _) = world(NetSide::Server, noon(), None, 1);
    let (mut client, _) = world(NetSide::Client, noon(), None, 1);
    server.insert_resource(calendar);
    client.insert_resource(calendar);
    let source = [client.spawn()];
    let regions = [client.spawn(), client.spawn()];
    // As a system that runs before the weather's: after the grid's update of this tick.
    let late = |world: &mut World| {
        euc_weather::tick_weather(world, TICK_S);
        world.insert_resource(grid_of(4, SEED));
        world.run_schedule();
    };
    late(&mut server);
    assert!(every::<NetWeatherRegions>(&mut server).is_empty());
    tick(&mut server);
    hand_over::<NetWeatherClock>(&mut server, &mut client, &source);
    hand_over::<NetWeatherAuthored>(&mut server, &mut client, &source);
    hand_over::<NetWeatherRegions>(&mut server, &mut client, &regions);
    late(&mut client);
    assert_eq!(sync(&client), WeatherSync::Following);
    tick(&mut client);
    assert_eq!(differ(&server, &client), None);
}

#[test]
fn wet_ground_is_wet_for_a_joiner() {
    let mut s = Session::new(noon(), Some(grid_of(8, SEED)));
    let rain = WeatherState::of_kind(WeatherKind::Rain, 0.7, 12.0, 0.6);
    let over = grid_mut(&mut s.world).push_override(WeatherOverride::world(RANK_MATCH, rain));
    // An hour of rain: 1,800 ticks of 2 game seconds.
    s.alone(1_800);
    let i = s.join(Some(grid_of(8, SEED)), None);
    s.until(i, WeatherSync::Following, 120);
    let off = |s: &Session| {
        let mut most = 0.0f32;
        for id in (0..64).map(RegionId) {
            let a = wetness(&s.world).region(id).unwrap();
            let b = wetness(&s.clients[i].world).region(id).unwrap();
            for (x, y) in [
                (a.wetness, b.wetness),
                (a.puddle, b.puddle),
                (a.mud, b.mud),
                (a.exposure, b.exposure),
                (a.snow_m, b.snow_m),
            ] {
                most = most.max((x - y).abs());
            }
        }
        most
    };
    assert!(wetness(&s.world).region(RegionId(3)).unwrap().wetness > 0.9);
    assert!(off(&s) < 0.02, "{}", off(&s));

    // It rains on. Under a roof the ground dries, and no turn makes it as wet as the open.
    let roof = |s: &Session| {
        let classes = wetness(&s.clients[i].world).region_classes(RegionId(3));
        classes.unwrap()[0]
    };
    let water = |g: SurfaceSample| g.wetness + g.puddle;
    let first = water(roof(&s));
    let mut least = first;
    for _ in 0..1_200 {
        s.step();
        let now = water(roof(&s));
        assert!(now <= least + 1e-6, "the ground under a roof got wet again");
        least = now;
    }
    assert!(least < first - 0.01, "it did not dry: {first} to {least}");
    assert!(off(&s) < 0.02, "{}", off(&s));
    grid_mut(&mut s.world).pop_override(over);
    // Ground that is far off is mended by its turn.
    let dry = SurfaceSample::default();
    let client = &mut s.clients[i].world;
    let ground: &mut euc_weather::SurfaceWetness = client.resource_mut().unwrap();
    ground.set_region(RegionId(3), dry);
    grid_mut(&mut s.world).set_region(RegionId(3), rain);
    s.run(30);
    assert!(off(&s) < 0.05, "{}", off(&s));
}

/// Counts warnings.
struct Warnings(Arc<AtomicUsize>);

impl tracing::Subscriber for Warnings {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        *metadata.level() <= tracing::Level::WARN
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        if event.metadata().target().ends_with("::weather") {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[test]
fn another_grid_is_not_followed() {
    let desc = euc_weather::WeatherGridDesc::centred(4, 4, DEFAULT_CELL_M, SEED);
    let mut climate = euc_weather::ClimateProfile::temperate();
    climate.dwell_max_s += 1.0;
    let others = [
        ("seed", grid_of(4, SEED + 1)),
        ("size", grid_of(5, SEED)),
        ("climate", WeatherGrid::new(desc, climate).unwrap()),
    ];
    for (what, other) in others {
        let warnings = Arc::new(AtomicUsize::new(0));
        let _guard = tracing::subscriber::set_default(Warnings(Arc::clone(&warnings)));
        let mut s = Session::new(noon(), Some(grid_of(4, SEED)));
        grid_mut(&mut s.world).push_override(WeatherOverride::world(RANK_MATCH, storm()));
        let i = s.join(Some(other), None);
        s.until(i, WeatherSync::OtherGrid, 120);
        s.run(300);
        assert_eq!(sync(&s.clients[i].world), WeatherSync::OtherGrid, "{what}");
        assert_eq!(warnings.load(Ordering::Relaxed), 1, "{what}");
        let apart = clock(&s.world).seconds() - clock(&s.clients[i].world).seconds();
        assert!(apart.abs() < 30.0, "{what}: the clock is {apart} off");
        // Clear, and none of the server's.
        let shown = grid(&s.clients[i].world).region_state(RegionId(3)).unwrap();
        assert_eq!(shown.kind, WeatherKind::Clear, "{what}");
        assert_eq!(grid(&s.clients[i].world).overrides().count(), 0);
        // The server gets the client's own grid in its place: that one is followed.
        let same = WeatherGrid::new(
            *grid(&s.clients[i].world).desc(),
            grid(&s.clients[i].world).climate().clone(),
        )
        .unwrap();
        s.world.insert_resource(same);
        s.until(i, WeatherSync::Following, 120);
        s.run(5);
        assert_eq!(s.off(i), None, "{what}");
    }
}

#[test]
fn a_world_without_a_grid_sends_its_clock() {
    let mut s = Session::new(noon(), None);
    let i = s.join(Some(grid_of(4, SEED)), None);
    let j = s.join(None, None);
    s.until(i, WeatherSync::ClockOnly, 120);
    s.until(j, WeatherSync::ClockOnly, 120);
    s.run(200);
    let apart = clock(&s.world).seconds() - clock(&s.clients[i].world).seconds();
    assert!(apart.abs() <= 30.0, "{apart}");
    // It gets its grid later: whoever has one follows from then on.
    s.world.insert_resource(grid_of(4, SEED));
    s.until(i, WeatherSync::Following, 120);
    assert_eq!(s.off(i), None);
    assert_eq!(sync(&s.clients[j].world), WeatherSync::ClockOnly);
    // So does a client that gets its own later.
    s.clients[j].world.insert_resource(grid_of(4, SEED));
    s.until(j, WeatherSync::Following, 120);
    assert_eq!(s.off(j), None);
    // And it is gone again.
    s.world.remove_resource::<WeatherGrid>();
    s.until(i, WeatherSync::ClockOnly, 120);
    assert!(every::<NetWeatherRegions>(&mut s.clients[i].world).is_empty());
}

/// The bytes of the components that a tick changed.
fn changed<T: NetCodec>(was: &[T], is: &[T]) -> usize {
    assert_eq!(was.len(), is.len());
    let news = was.iter().zip(is).filter(|(was, is)| was != is);
    news.map(|(_, is)| bytes_of(is).len()).sum()
}

#[test]
fn a_quiet_second_is_small() {
    let (mut world, _) = world(NetSide::Server, noon(), Some(grid_of(16, SEED)), 1);
    // Into the afternoon, so that ramps are under way as in any game.
    for _ in 0..3_600 {
        tick(&mut world);
    }
    let mut seconds = Vec::new();
    for _ in 0..64 {
        let mut bytes = 0;
        for _ in 0..60 {
            let clocks = every::<NetWeatherClock>(&mut world);
            let authored = every::<NetWeatherAuthored>(&mut world);
            let regions = every::<NetWeatherRegions>(&mut world);
            tick(&mut world);
            bytes += changed(&clocks, &every(&mut world));
            bytes += changed(&authored, &every(&mut world));
            bytes += changed(&regions, &every(&mut world));
        }
        seconds.push(bytes);
    }
    let mean = seconds.iter().sum::<usize>() / seconds.len();
    let most = seconds.iter().max().unwrap();
    println!("a quiet second: {mean} bytes, at most {most}");
    assert!(mean <= 200, "{mean} bytes a quiet second");
    assert!(mean > 100, "the turn was not counted");

    // The most fronts there can be.
    let mut grid = grid_of(16, SEED);
    grid.update(&noon(), &Default::default());
    for n in 0..MAX_FRONTS {
        grid.spawn_front(front(n as f64 * 100.0, 1.0)).unwrap();
    }
    let authored = bytes_of(&AuthoredState::capture(&grid)).len();
    println!("32 fronts: {authored} bytes");
    assert!(authored <= 2_048, "{authored} bytes for 32 fronts");
}

#[test]
fn over_the_most_overrides_the_lowest_ranks_stay_behind() {
    let mut grid = grid_of(4, SEED);
    grid.update(&noon(), &Default::default());
    let ids: Vec<OverrideId> = (0..20)
        .map(|n| grid.push_override(WeatherOverride::world((n % 5) as i16, storm())))
        .collect();
    let net = AuthoredState::capture(&grid);
    assert_eq!(usize::from(net.override_count), MAX_NET_OVERRIDES);
    let sent: Vec<u32> = net.overrides.iter().map(|over| over.id).collect();
    // The four of rank 0 are 0, 5, 10 and 15; the rest stay in the order they were pushed in.
    let want: Vec<u32> = ids.iter().map(|id| id.0).filter(|id| id % 5 != 0).collect();
    assert_eq!(sent, want);
}

#[test]
fn a_big_world_is_taken_over_several_ticks() {
    let grid_of = || {
        let desc = euc_weather::WeatherGridDesc::centred(64, 40, DEFAULT_CELL_M, SEED);
        WeatherGrid::new(desc, euc_weather::ClimateProfile::temperate()).ok()
    };
    let (mut server, _) = world(NetSide::Server, fast(), grid_of(), 1);
    // A game day: what the regions carry is old by then.
    for _ in 0..3_600 {
        tick(&mut server);
    }
    let (mut client, _) = world(NetSide::Client, fast(), grid_of(), 1);
    let source = [client.spawn()];
    let regions: Vec<_> = (0..2_560 / REGIONS_PER_ENTITY)
        .map(|_| client.spawn())
        .collect();
    hand_over::<NetWeatherClock>(&mut server, &mut client, &source);
    hand_over::<NetWeatherAuthored>(&mut server, &mut client, &source);
    hand_over::<NetWeatherRegions>(&mut server, &mut client, &regions);
    // 1,024 regions a tick: whole after the third, and waiting until then.
    for n in 1..=3 {
        tick(&mut server);
        tick(&mut client);
        let want = if n < 3 {
            WeatherSync::Waiting
        } else {
            WeatherSync::Following
        };
        assert_eq!(sync(&client), want, "tick {n}");
    }
    assert_eq!(differ(&server, &client), None);
}

#[test]
fn a_big_fast_world_gets_round_in_time() {
    // The most regions at the fastest clock: a turn takes more of them, so that a client that
    // missed something is never further behind than its grid can catch up.
    let grid = WeatherGrid::new(
        euc_weather::WeatherGridDesc::centred(128, 80, DEFAULT_CELL_M, SEED),
        euc_weather::ClimateProfile::temperate(),
    )
    .unwrap();
    let (mut world, _) = world(NetSide::Server, fast(), Some(grid), 1);
    tick(&mut world);
    for turn in 0..2 {
        let was = every::<NetWeatherRegions>(&mut world);
        for _ in 0..60 {
            tick(&mut world);
        }
        let is = every::<NetWeatherRegions>(&mut world);
        assert_eq!(is.len(), 10_240 / REGIONS_PER_ENTITY);
        // The ground's time is new in each that has its turn.
        let changed = (0..is.len()).filter(|n| was[*n] != is[*n]);
        let first = 7 * turn;
        assert!(changed.eq(first..first + 7), "turn {turn}");
    }
}

#[test]
fn no_bytes_can_break_it() {
    let (mut server, _) = world(NetSide::Server, noon(), Some(grid_of(4, SEED)), 1);
    let weather = grid_mut(&mut server);
    weather.spawn_front(front(0.0, 3.0)).unwrap();
    weather
        .spawn_front(front(500.0, 3.0).with_profile(storm()))
        .unwrap();
    weather.push_override(WeatherOverride::region(RANK_MISSION, RegionId(2), storm()).holding());
    for _ in 0..200 {
        tick(&mut server);
    }
    let clocks = bytes_of(&every::<NetWeatherClock>(&mut server)[0]);
    let authored = every::<NetWeatherAuthored>(&mut server)[0];
    let regions = bytes_of(&every::<NetWeatherRegions>(&mut server)[1]);

    let (mut client, _) = world(
        NetSide::Client,
        WorldClock::default(),
        Some(grid_of(4, SEED)),
        1,
    );
    let source = client.spawn();
    let chains = client.spawn();
    let mut rng = Rng::stream(7, StreamId::from_name("weather.damage"));
    let (mut taken, mut refused) = (0, 0);
    fn damaged<T: NetCodec>(bytes: &[u8], rng: &mut Rng) -> Option<T> {
        let mut bytes = bytes.to_vec();
        for _ in 0..1 + rng.next_u64() % 4 {
            let at = rng.next_u64() as usize % bytes.len();
            bytes[at] ^= 1 << (rng.next_u64() % 8);
        }
        if rng.next_u64().is_multiple_of(8) {
            bytes.truncate(rng.next_u64() as usize % bytes.len());
        }
        T::decode(&mut BitReader::new(&bytes)).ok()
    }
    let authored_bytes = bytes_of(&authored);
    for n in 0..100_000 {
        let took = match n % 3 {
            0 => damaged::<NetWeatherClock>(&clocks, &mut rng)
                .map(|net| client.insert(source, net).unwrap()),
            1 => damaged::<NetWeatherAuthored>(&authored_bytes, &mut rng).map(|mut net| {
                // Another fingerprint would only stop the rest from being read.
                net.state.fingerprint = authored.state.fingerprint;
                client.insert(source, net).unwrap();
            }),
            _ => damaged::<NetWeatherRegions>(&regions, &mut rng)
                .map(|net| client.insert(chains, net).unwrap()),
        };
        match took {
            Some(()) => taken += 1,
            None => refused += 1,
        }
        // A few messages a tick, as after a stall.
        if n % 10 == 0 {
            tick(&mut client);
            assert!(clock(&client).game_seconds.is_finite());
            for id in (0..16).map(RegionId) {
                let state = grid(&client).region_state(id).unwrap();
                let numbers = [
                    state.intensity,
                    state.cloud_cover,
                    state.precip_mm_per_h,
                    state.fog_density,
                    state.temperature_c,
                    state.humidity,
                    state.lightning_per_min,
                ];
                assert!(numbers.iter().all(|v| v.is_finite()), "{n}: {state:?}");
                let ground = wetness(&client).region(id).unwrap();
                assert!(ground.wetness.is_finite() && ground.snow_m.is_finite());
            }
        }
    }
    println!("{taken} taken, {refused} refused");
    assert!(taken > 10_000 && refused > 10_000);
}

/// A file the recording's writer fills.
#[derive(Clone, Default)]
struct File(Arc<Mutex<Vec<u8>>>);

impl Write for File {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_replay_has_the_weather() {
    let mut s = Session::new(noon(), Some(grid_of(8, SEED)));
    let file = File::default();
    let mut desc = ReplayDesc::new(0x57_4852);
    desc.chunk_ticks = Some(300);
    desc.when_behind = WhenBehind::Wait;
    s.core.start_replay(desc, Box::new(file.clone())).unwrap();
    // The server's world at some ticks: its grid and its clock.
    let mut kept = Vec::new();
    for tick in 1..=1_800u64 {
        match tick {
            200 => grid_mut(&mut s.world).set_region(RegionId(50), storm()),
            500 => {
                let weather = grid_mut(&mut s.world);
                weather.spawn_front(front(0.0, 5.0)).unwrap();
            }
            900 => {
                let weather = grid_mut(&mut s.world);
                weather.push_override(WeatherOverride::world(RANK_MATCH, storm()));
            }
            1_000 => clock_mut(&mut s.world).set_seconds(noon().seconds() + 5.0 * DAY_S),
            _ => {}
        }
        s.step();
        if tick % 100 == 0 {
            let mut copy = World::new(Default::default());
            copy.insert_resource(grid(&s.world).clone());
            copy.insert_resource(*clock(&s.world));
            kept.push((tick, copy));
        }
    }
    s.core.finish_replay().unwrap().unwrap();
    let bytes = file.0.lock().unwrap().clone();

    let (mut player, registry) = world(
        NetSide::Client,
        WorldClock::default(),
        Some(grid_of(8, SEED)),
        1,
    );
    let channels = ReplicationChannels::from_layout(&layout()).unwrap();
    let mut client = ReplicationClient::new(Arc::clone(&registry), channels);
    let mut reader =
        ReplayReader::open(ReplaySource::Bytes(bytes.as_slice().into()), &registry).unwrap();
    // On, on, back over the jump of the clock, and back a little.
    for from in [1u64, 1_050, 650, 420] {
        reader.seek(&mut client, &mut player, from).unwrap();
        tick(&mut player);
        for at in from + 1..=from + 360 {
            reader.step_into(&mut client, &mut player, 1).unwrap();
            tick(&mut player);
            // The clock is told once a second, and brought in over two.
            if at >= from + 180
                && let Some((_, server)) = kept.iter().find(|(tick, _)| *tick == at)
            {
                assert_eq!(sync(&player), WeatherSync::Following);
                assert_eq!(differ(server, &player), None, "from {from}, tick {at}");
                let apart = clock(server).seconds() - clock(&player).seconds();
                assert!(apart.abs() <= 30.0, "from {from}, tick {at}: {apart}");
            }
        }
    }
}

/// `n` by `m` regions with fronts, for the bench.
fn busy(width: u32, height: u32) -> World {
    let grid = WeatherGrid::new(
        euc_weather::WeatherGridDesc::centred(width, height, DEFAULT_CELL_M, SEED),
        euc_weather::ClimateProfile::temperate(),
    )
    .unwrap();
    let (mut world, _) = world(NetSide::Server, noon(), Some(grid), 1);
    for n in 0..8 {
        grid_mut(&mut world)
            .spawn_front(front(f64::from(n) * 900.0, 0.5))
            .unwrap();
    }
    for _ in 0..120 {
        tick(&mut world);
    }
    world
}

/// Marks 64 regions in eight entities, and the authored part, as changed by hand.
fn touch(world: &mut World, n: u32) {
    let weather = grid_mut(world);
    for id in 0..64 {
        let state = WeatherState::of_kind(WeatherKind::Rain, (n % 90) as f32 / 90.0, 12.0, 0.5);
        weather.set_region(RegionId(id), state);
    }
    let gone = weather.fronts().next().map(|(id, _)| id).unwrap();
    weather.despawn_front(gone);
    weather.spawn_front(front(f64::from(n % 50), 0.5)).unwrap();
}

/// Writes and encodes what [`touch`] changed. The bytes.
fn snapshot(world: &mut World, buf: &mut [u8]) -> usize {
    world.run_schedule();
    let mut bytes = 0;
    let mut w = BitWriter::new(buf);
    for net in world.query::<&NetWeatherAuthored>().iter(world) {
        net.encode(&mut w).unwrap();
    }
    for net in world.query::<&NetWeatherRegions>().iter(world) {
        if net.state.first < 64 {
            net.encode(&mut w).unwrap();
        }
    }
    bytes += w.finish();
    bytes
}

#[test]
fn the_bench_does_its_work() {
    let mut world = busy(16, 16);
    let mut buf = vec![0u8; 1 << 16];
    touch(&mut world, 1);
    assert!(snapshot(&mut world, &mut buf) > 64 * 20 + 8 * 32);
    let nets = every::<NetWeatherRegions>(&mut world);
    let rain = nets[..8].iter().flat_map(|net| &net.state.chains);
    assert!(rain.clone().all(|chain| chain.to.kind == WeatherKind::Rain));
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
#[allow(clippy::disallowed_methods, clippy::disallowed_types)]
fn bench_snapshot() {
    use euc_verify_harness::bench;
    use std::time::Instant;
    // Alone in this process for the whole bench (VER-26).
    let _alone = bench::exclusive();
    let mut world = busy(16, 16);
    let mut buf = vec![0u8; 1 << 16];
    let mut n = 0;
    let mut sample = || {
        n += 1;
        touch(&mut world, n);
        let started = Instant::now();
        std::hint::black_box(snapshot(&mut world, &mut buf));
        started.elapsed().as_secs_f64() * 1.0e3
    };
    for _ in 0..20 {
        sample();
    }
    let samples: Vec<f64> = (0..bench::sample_count() * 10).map(|_| sample()).collect();
    // Under the name of its budget row, which is the weather's.
    bench::record("euc_weather::bench_snapshot", "ms", &samples);

    // Printed, not recorded: the longest tick of a client that gets everything at once. The server has gone round
    // once, so that its regions were written as long ago as they ever are.
    for (width, height, scale) in [(16, 16, 120.0), (128, 80, 120.0), (128, 80, MAX_TIME_SCALE)] {
        let mut server = busy(width, height);
        clock_mut(&mut server).set_time_scale(scale);
        // Five ticks a second: longer ones would pass for a clock that was set.
        let slow = euc_gameplay::GameplayClock {
            tick_dt: 0.2,
            ..Default::default()
        };
        server.insert_resource(slow);
        for _ in 0..5 * (width * height / REGIONS_PER_ENTITY as u32 + 10) {
            euc_weather::tick_weather(&mut server, 0.2);
            server.run_schedule();
        }
        let clocks = every::<NetWeatherClock>(&mut server)[0];
        let authored = every::<NetWeatherAuthored>(&mut server)[0];
        let regions = every::<NetWeatherRegions>(&mut server);
        let oldest = regions.iter().map(|net| net.state.ground_at_s);
        let oldest = clocks.state.game_seconds - oldest.fold(f64::MAX, f64::min);
        let (mut late, mut ticks) = (0, 0);
        let mut times: Vec<f64> = (0..7)
            .map(|_| {
                let own = WeatherGrid::new(*grid(&server).desc(), grid(&server).climate().clone());
                let (mut client, _) =
                    skies::world(NetSide::Client, WorldClock::default(), own.ok(), 1);
                tick(&mut client);
                let source = client.spawn();
                client.insert(source, clocks).unwrap();
                client.insert(source, authored).unwrap();
                for net in &regions {
                    let entity = client.spawn();
                    client.insert(entity, *net).unwrap();
                }
                late = grid(&client).decisions_taken();
                let mut most = 0.0f64;
                ticks = 0;
                while sync(&client) != WeatherSync::Following {
                    let started = Instant::now();
                    client.run_schedule();
                    most = most.max(started.elapsed().as_secs_f64() * 1.0e3);
                    ticks += 1;
                }
                late = grid(&client).decisions_taken() - late;
                most
            })
            .collect();
        times.sort_by(f64::total_cmp);
        println!(
            "a join with {} regions at {scale}: at most {:.3} ms in each of {ticks} ticks, {late} \
             decisions, the oldest {:.1} h",
            width * height,
            times[3],
            oldest / 3_600.0
        );
    }
}
