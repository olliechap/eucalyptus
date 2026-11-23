//! WTHR-05: the wind field driven by the weather grid's regions and fronts.

use std::sync::{Arc, Mutex};

use euc_ecs::{World, WorldDesc};
use euc_kernel::{App, AppDesc, AppMode};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_weather::{
    ClimateProfile, FrontKind, RegionId, SeasonCalendar, SeasonTable, WeatherFront, WeatherGrid,
    WeatherGridDesc, WeatherKind, WeatherOverride, WeatherPlugin, WeatherState, WindField,
    WindProfile, WindQuery, WindRose, WindSample, WorldClock, FRONT_WIND_FACTOR, RANK_MISSION,
    WIND_EPOCH_S, WIND_TURN_SHARE,
};

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

fn bits(sample: &WindSample) -> [u32; 5] {
    [
        sample.velocity_m_s.x.to_bits(),
        sample.velocity_m_s.y.to_bits(),
        sample.velocity_m_s.z.to_bits(),
        sample.gust.to_bits(),
        sample.turbulence.to_bits(),
    ]
}

/// A grid and a wind field following it, built from scratch and run through `days` of clock.
fn build(seed: u64, climate: ClimateProfile, days: f64) -> (WeatherGrid, WindField, WorldClock) {
    let mut grid = WeatherGrid::new(WeatherGridDesc::centred(8, 8, 2048, seed), climate).unwrap();
    let calendar = SeasonCalendar::default();
    let mut clock = WorldClock::at(0, 90, 0.0);
    grid.update(&clock, &calendar);
    grid.spawn_front(WeatherFront::new(
        FrontKind::StormCell,
        at(-9_000.0, 2_000.0),
        Vec3::new(0.05, 0.0, 0.0),
        9_000.0,
    ))
    .unwrap();
    let steps = (days * 24.0) as u32;
    for _ in 0..steps {
        clock.set_seconds(clock.game_seconds + 3_600.0);
        grid.update(&clock, &calendar);
    }
    let mut wind = WindField::default();
    wind.follow(&grid);
    (grid, wind, clock)
}

/// A climate where it is always clear and the wind always comes from one compass bin.
fn steady(bin: usize, speed: f32) -> ClimateProfile {
    let mut row = [0.0; 8];
    row[WeatherKind::Clear.index()] = 1.0;
    let mut rose = WindRose {
        speed_m_s: [0.0; 8],
        weight: [0.0; 8],
    };
    rose.speed_m_s[bin] = speed;
    rose.weight[bin] = 1.0;
    ClimateProfile {
        probabilities: SeasonTable::uniform(row),
        wind_rose: rose,
        ..ClimateProfile::temperate()
    }
}

/// The gate: two fields built apart from the same seed and clock history give bit-identical
/// wind for 10k queries, sampling changes nothing, and another seed gives other wind.
#[test]
fn wind_from_the_weather_is_pure() {
    let (_, a, clock) = build(5, ClimateProfile::temperate(), 2.0);
    let (_, b, _) = build(5, ClimateProfile::temperate(), 2.0);
    let (_, other, _) = build(6, ClimateProfile::temperate(), 2.0);
    assert!(a.follows_weather());
    let queries: Vec<WindQuery> = (0..10_000)
        .map(|i| WindQuery {
            pos: at(
                f64::from(i % 173) * 97.3 - 8_400.0,
                f64::from(i % 89) * 191.7 - 8_500.0,
            ),
            altitude_m: (i % 60) as f32 * 2.5,
            // Around now, and across several epochs and their turns.
            t_game_s: clock.game_seconds + f64::from(i) * 13.7 - 20_000.0,
        })
        .collect();
    let mut differs = false;
    let first: Vec<[u32; 5]> = queries
        .iter()
        .map(|q| bits(&a.sample(q.pos, q.altitude_m, q.t_game_s)))
        .collect();
    for (q, expected) in queries.iter().zip(&first) {
        let sb = b.sample(q.pos, q.altitude_m, q.t_game_s);
        assert_eq!(bits(&sb), *expected);
        // Asking again, in another order, gives the same: no hidden state.
        assert_eq!(bits(&a.sample(q.pos, q.altitude_m, q.t_game_s)), *expected);
        differs |= bits(&other.sample(q.pos, q.altitude_m, q.t_game_s)) != *expected;
        assert!(sb.velocity_m_s.length().is_finite());
    }
    assert!(differs, "another seed should give other wind");
    // The batch is the same function.
    let mut out = vec![WindSample::default(); queries.len()];
    a.sample_batch(&queries, &mut out);
    assert!(out.iter().zip(&first).all(|(s, e)| bits(s) == *e));
    // Following the same grid again changes nothing.
    let (grid, mut again, _) = build(5, ClimateProfile::temperate(), 2.0);
    let before = bits(&again.sample(at(100.0, 200.0), 10.0, clock.game_seconds));
    again.follow(&grid);
    assert_eq!(
        bits(&again.sample(at(100.0, 200.0), 10.0, clock.game_seconds)),
        before
    );
}

#[test]
fn the_prevailing_wind_comes_from_the_climates_wind_rose() {
    // From the west (bin 6) at 8 m/s: it blows toward +X, within the bin's 45 degrees, at the
    // bin's speed give or take a quarter.
    let (_, wind, _) = build(1, steady(6, 8.0), 0.0);
    for epoch in 0..200 {
        let (direction, speed) = wind.prevailing((f64::from(epoch) + 0.3) * WIND_EPOCH_S);
        assert!((direction.length() - 1.0).abs() < 1e-5);
        assert!(direction.x > 0.92, "epoch {epoch}: {direction:?}");
        assert!(direction.z.abs() < 0.39 && direction.y == 0.0);
        assert!((6.0..=10.0).contains(&speed), "{speed}");
    }
    // From the north (bin 0): toward +Z, which is south.
    let (_, north, _) = build(1, steady(0, 5.0), 0.0);
    assert!(north.prevailing(1_000.0).0.z > 0.92);
    // From the east (bin 2): toward -X.
    let (_, east, _) = build(1, steady(2, 5.0), 0.0);
    assert!(east.prevailing(1_000.0).0.x < -0.92);

    // Over many epochs the directions follow the rose's weights: the temperate rose is mostly
    // westerly, and a bin with no weight is never drawn.
    let mut climate = ClimateProfile::temperate();
    climate.wind_rose.weight[2] = 0.0; // never from the east
    let (_, wind, _) = build(9, climate, 0.0);
    let (mut westerly, mut from_east) = (0, 0);
    for epoch in 0..2_000 {
        let (direction, _) = wind.prevailing((f64::from(epoch) + 0.1) * WIND_EPOCH_S);
        if direction.x > 0.3 {
            westerly += 1;
        }
        if direction.x < -0.93 {
            from_east += 1;
        }
    }
    assert!(westerly > 1_100, "{westerly}");
    assert_eq!(from_east, 0);
    // The sample blows along the prevailing wind, and fronts ride it faster.
    let t = 0.4 * WIND_EPOCH_S;
    let (direction, speed) = wind.prevailing(t);
    assert!(
        wind.sample(at(0.0, 0.0), 10.0, t)
            .velocity_m_s
            .dot(direction)
            > 0.0
    );
    let front = wind.front_velocity(t);
    assert!((front.length() - speed * FRONT_WIND_FACTOR).abs() < 1e-4);
    assert!(front.dot(direction) > 0.0);
    // A field that follows nothing reports its profile.
    let plain = WindField::default();
    assert_eq!(
        plain.prevailing(123.0),
        (plain.direction(), plain.profile().speed_m_s)
    );
    assert!(!plain.follows_weather());
}

#[test]
fn the_wind_turns_between_epochs_without_a_jump() {
    let (_, wind, _) = build(3, ClimateProfile::temperate(), 0.0);
    let pos = at(321.0, -654.0);
    let mut turned = 0.0f32;
    for epoch in 1..40 {
        let boundary = f64::from(epoch) * WIND_EPOCH_S;
        // Either side of the boundary, and of the start of the turn, the wind is the same.
        for t in [boundary, boundary - WIND_TURN_SHARE * WIND_EPOCH_S] {
            let (a, b) = (
                wind.sample(pos, 20.0, t - 0.01),
                wind.sample(pos, 20.0, t + 0.01),
            );
            assert!((a.velocity_m_s - b.velocity_m_s).length() < 0.05, "at {t}");
        }
        let (before, _) = wind.prevailing(boundary - 0.5 * WIND_EPOCH_S);
        let (after, _) = wind.prevailing(boundary + 0.5 * WIND_EPOCH_S);
        turned += (before - after).length();
        // Through the turn the prevailing wind's velocity moves steadily from one to the
        // other. (Its direction alone may swing fast: opposite winds pass through a lull.)
        let velocity = |t: f64| {
            let (direction, speed) = wind.prevailing(t);
            direction * speed
        };
        let mut last = velocity(boundary - WIND_TURN_SHARE * WIND_EPOCH_S);
        for step in 0..=50 {
            let t = boundary - WIND_TURN_SHARE * WIND_EPOCH_S * (1.0 - f64::from(step) / 50.0);
            let now = velocity(t);
            assert!((now - last).length() < 0.6, "epoch {epoch} step {step}");
            last = now;
        }
    }
    assert!(
        turned > 5.0,
        "the wind should change between epochs: {turned}"
    );
}

#[test]
fn stormy_regions_are_windier_and_gustier_than_clear_ones() {
    let calendar = SeasonCalendar::default();
    let mut grid =
        WeatherGrid::new(WeatherGridDesc::centred(8, 1, 2048, 2), steady(6, 6.0)).unwrap();
    let clock = WorldClock::at(0, 90, 12.0);
    grid.update(&clock, &calendar);
    let storm = RegionId(6);
    let foggy = RegionId(1);
    grid.set_region(
        storm,
        WeatherState::of_kind(WeatherKind::Storm, 1.0, 10.0, 0.5),
    );
    grid.set_region(
        foggy,
        WeatherState::of_kind(WeatherKind::Fog, 1.0, 10.0, 0.5),
    );
    assert_eq!(grid.region_wind(storm), Some((2.2, 2.5)));
    assert_eq!(grid.region_wind(RegionId(3)), Some((1.0, 1.0)));
    assert_eq!(grid.region_wind(RegionId(99)), None);
    let mut wind = WindField::new(WindProfile {
        turbulence_strength: 0.0,
        ..WindProfile::default()
    })
    .unwrap();
    wind.follow(&grid);
    let t = clock.game_seconds;
    // Mean speed over a stretch of time, so gusts average out.
    let mean = |region: RegionId| {
        let pos = grid.region_centre(region).unwrap();
        let (mut sum, mut low, mut high) = (0.0f32, f32::MAX, f32::MIN);
        for i in 0..400 {
            let speed = wind
                .sample(pos, 10.0, t + f64::from(i) * 1.7)
                .velocity_m_s
                .length();
            sum += speed;
            low = low.min(speed);
            high = high.max(speed);
        }
        (sum / 400.0, high - low)
    };
    let (clear_mean, clear_spread) = mean(RegionId(3));
    let (storm_mean, storm_spread) = mean(storm);
    let (fog_mean, fog_spread) = mean(foggy);
    assert!(
        storm_mean > clear_mean * 1.8,
        "{storm_mean} vs {clear_mean}"
    );
    assert!(fog_mean < clear_mean * 0.6, "{fog_mean} vs {clear_mean}");
    assert!(storm_spread > clear_spread * 2.0 && fog_spread < clear_spread);
    // Between two regions the wind blends: half way from clear (4) to the storm (6) is region 5,
    // itself clear, so sample between 5 and 6.
    let (a, b) = (
        grid.region_centre(RegionId(5)).unwrap(),
        grid.region_centre(storm).unwrap(),
    );
    let mut last = 0.0f32;
    for step in 0..=10 {
        let x = a.0.x + (b.0.x - a.0.x) * f64::from(step) / 10.0;
        // The same instant everywhere, high up where the profile is flat; gusts off.
        let speed = mean_speed_without_gusts(&grid, x, t);
        assert!(speed >= last - 1e-4, "step {step}");
        last = speed;
    }
    // Speed still rises with height under the weather.
    let pos = grid.region_centre(storm).unwrap();
    let mut last = -1.0f32;
    for step in 0..40 {
        let speed = wind.sample(pos, step as f32 * 8.0, t).velocity_m_s.length();
        assert!(speed >= last);
        last = speed;
    }
}

/// The mean wind speed at `x` along the row of a one-row grid, from a field with no gusts.
fn mean_speed_without_gusts(grid: &WeatherGrid, x: f64, t: f64) -> f32 {
    let mut wind = WindField::new(WindProfile {
        gust_strength: 0.0,
        turbulence_strength: 0.0,
        ..WindProfile::default()
    })
    .unwrap();
    wind.follow(grid);
    wind.sample(at(x, 0.0), 10.0, t).velocity_m_s.length()
}

#[test]
fn fronts_and_overrides_reach_the_wind() {
    let calendar = SeasonCalendar::default();
    let mut grid =
        WeatherGrid::new(WeatherGridDesc::centred(8, 8, 2048, 2), steady(6, 6.0)).unwrap();
    let mut clock = WorldClock::at(0, 90, 12.0);
    grid.update(&clock, &calendar);
    let centre = grid.region_centre(RegionId(27)).unwrap();
    let calm = mean_speed_without_gusts_at(&grid, centre, clock.game_seconds);
    grid.spawn_front(WeatherFront::new(
        FrontKind::StormCell,
        centre,
        Vec3::ZERO,
        6_000.0,
    ))
    .unwrap();
    clock.set_seconds(clock.game_seconds + 300.0);
    grid.update(&clock, &calendar);
    let building = mean_speed_without_gusts_at(&grid, centre, clock.game_seconds);
    clock.set_seconds(clock.game_seconds + 900.0);
    grid.update(&clock, &calendar);
    let under = mean_speed_without_gusts_at(&grid, centre, clock.game_seconds);
    // The wind picks up as the front builds, with no jump when its weather's kind flips.
    assert!(
        calm < building && building < under,
        "{calm} {building} {under}"
    );
    assert!(under > calm * 1.8);
    let outside = mean_speed_without_gusts_at(&grid, at(-7_000.0, -7_000.0), clock.game_seconds);
    assert!((outside - calm).abs() < calm * 0.01);
    // An override's weather sets the wind over the front's.
    let over = grid.push_override(WeatherOverride::world(
        RANK_MISSION,
        WeatherState::of_kind(WeatherKind::Fog, 1.0, 8.0, 0.9),
    ));
    let fogged = mean_speed_without_gusts_at(&grid, centre, clock.game_seconds);
    assert!(fogged < calm * 0.5);
    grid.pop_override(over);
    assert_eq!(
        mean_speed_without_gusts_at(&grid, centre, clock.game_seconds),
        under
    );
}

fn mean_speed_without_gusts_at(grid: &WeatherGrid, pos: WorldPos, t: f64) -> f32 {
    let mut wind = WindField::new(WindProfile {
        gust_strength: 0.0,
        turbulence_strength: 0.0,
        ..WindProfile::default()
    })
    .unwrap();
    wind.follow(grid);
    wind.sample(pos, 10.0, t).velocity_m_s.length()
}

#[test]
fn a_field_that_follows_nothing_is_the_p2_wind() {
    // The stub's wind is unchanged: a field with no grid blows along its profile.
    let wind = WindField::default();
    let s = wind.sample(at(10.0, 20.0), 10.0, 5.0);
    assert!(s.velocity_m_s.dot(wind.direction()) > 0.0);
    // Following then unfollowing gives the profile's wind back, bit for bit.
    let (grid, _, _) = build(4, ClimateProfile::temperate(), 0.0);
    let mut followed = WindField::default();
    followed.follow(&grid);
    assert!(followed.follows_weather());
    followed.unfollow();
    assert_eq!(bits(&followed.sample(at(10.0, 20.0), 10.0, 5.0)), bits(&s));
    // Odd input does not panic under the weather either.
    followed.follow(&grid);
    for (pos, altitude, t) in [
        (at(f64::NAN, 1.0e300), f32::NAN, f64::NAN),
        (at(4.0e9, -4.0e9), 1.0e6, 1.0e12),
        (at(0.0, 0.0), -5.0, -1.0e6),
    ] {
        assert!(followed
            .sample(pos, altitude, t)
            .velocity_m_s
            .length()
            .is_finite());
    }
}

#[test]
fn the_plugin_makes_a_wind_field_follow_the_grid() {
    let make_grid = || {
        WeatherGrid::new(
            WeatherGridDesc::centred(4, 4, 2048, 8),
            ClimateProfile::temperate(),
        )
        .unwrap()
    };
    let world = Arc::new(Mutex::new(World::new(WorldDesc::default())));
    {
        let mut world = world.lock().unwrap();
        world.insert_resource(make_grid());
        world.insert_resource(WindField::default());
    }
    let mut app = App::new(AppDesc {
        mode: AppMode::Headless,
        workers: Some(1),
        ..AppDesc::default()
    })
    .unwrap();
    let start = WorldClock::new(86_400.0 * 50.0, 1440.0);
    app.add_plugin(&WeatherPlugin::new(Arc::clone(&world)).with_clock(start))
        .unwrap();
    assert!(world
        .lock()
        .unwrap()
        .resource::<WindField>()
        .unwrap()
        .follows_weather());
    app.step_ticks(600);
    let handle = Arc::clone(&world);
    let mut world = world.lock().unwrap();
    let clock = *world.resource::<WorldClock>().unwrap();
    // The same as a field made to follow the grid by hand.
    let mut by_hand = WindField::default();
    by_hand.follow(world.resource::<WeatherGrid>().unwrap());
    let wind = world.resource::<WindField>().unwrap();
    for i in 0..200 {
        let pos = at(
            f64::from(i) * 40.0 - 4_000.0,
            f64::from(i) * -31.0 + 3_000.0,
        );
        assert_eq!(
            bits(&wind.sample(pos, 10.0, clock.game_seconds)),
            bits(&by_hand.sample(pos, 10.0, clock.game_seconds))
        );
    }
    // A field that opts out keeps its profile's wind.
    let mut steady = WindField::default();
    steady.set_auto_follow(false);
    world.insert_resource(steady);
    drop(world);
    app.step_ticks(10);
    let world = handle.lock().unwrap();
    assert!(!world.resource::<WindField>().unwrap().follows_weather());
}

/// ENV-13: a frame of the field evaluated on the CPU is `sample`, bit for bit, steady or
/// following, in an epoch and in the turn to the next, near and far from the origin.
#[test]
fn a_frame_evaluates_to_the_same_bits_as_sample() {
    let (_, following, clock) = build(7, ClimateProfile::temperate(), 2.0);
    let mut steady = WindField::default();
    steady.set_gust_boost(0.2);
    let epoch_start = (clock.seconds() / WIND_EPOCH_S).floor() * WIND_EPOCH_S;
    let in_turn = epoch_start + WIND_EPOCH_S * (1.0 - WIND_TURN_SHARE * 0.5);
    let times = [clock.seconds(), in_turn, epoch_start + 1.0, 0.0];
    for field in [&steady, &following] {
        for &t in &times {
            let frame = field.frame(t);
            assert_eq!(frame.regions.is_some(), field.follows_weather());
            for i in 0..200 {
                let p = WorldPos(DVec3::new(
                    -9_000.0 + i as f64 * 97.3,
                    3.0,
                    6_000.0 - i as f64 * 61.7 + if i % 2 == 0 { 90_000.0 } else { 0.0 },
                ));
                let altitude = (i % 13) as f32 * 7.5;
                let want = field.sample(p, altitude, t);
                let got = field.sample_in(&frame, p, altitude);
                assert_eq!(bits(&got), bits(&want), "t {t} point {i}");
            }
        }
    }
    let turning = following.frame(in_turn);
    assert!(
        turning.turn > 0.0 && turning.turn <= 1.0,
        "{}",
        turning.turn
    );
    assert_ne!(turning.flows[0].salt, turning.flows[1].salt);
}

/// A digest of a following field's samples over three days of epochs, turns included, and of
/// the plain field: WTHR-13 made sampling faster and kept every bit, which this pins.
#[test]
fn wind_samples_keep_their_bits() {
    let (grid, wind, clock) = build(21, ClimateProfile::temperate(), 1.0);
    let now = clock.seconds();
    let mut digest = 0xcbf2_9ce4_8422_2325u64;
    let mut eat = |sample: &WindSample| {
        for word in bits(sample) {
            digest = (digest ^ u64::from(word)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    let plain = WindField::default();
    let mut queries = Vec::new();
    for k in 0..600u32 {
        let f = f64::from(k);
        let pos = at(
            (f * 137.0) % 16_000.0 - 8_000.0,
            (f * 251.0) % 16_000.0 - 8_000.0,
        );
        let altitude_m = (k % 7) as f32 * 9.0;
        // From two epochs back to three ahead, across turns and out of any cache.
        let t = now + (f / 600.0 * 5.0 - 2.0) * WIND_EPOCH_S;
        eat(&wind.sample(pos, altitude_m, t));
        eat(&plain.sample(pos, altitude_m, t));
        queries.push(WindQuery {
            pos,
            altitude_m,
            t_game_s: t,
        });
    }
    let mut out = vec![WindSample::default(); queries.len()];
    wind.sample_batch(&queries, &mut out);
    out.iter().for_each(&mut eat);
    for k in 0..40 {
        let (direction, speed) = wind.prevailing(now + f64::from(k) * 3_000.0);
        digest = (digest ^ u64::from(direction.x.to_bits() ^ speed.to_bits()))
            .wrapping_mul(0x0100_0000_01b3);
    }
    assert!(grid.region_count() > 0);
    assert_eq!(digest, 0x68d5_9cb9_6c83_acaf, "{digest:#x}");
}
