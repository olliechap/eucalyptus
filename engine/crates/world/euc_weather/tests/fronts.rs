//! WTHR-04: fronts that move across the grid, and the override stack.

use euc_math::{DVec3, Vec3, WorldPos};
use euc_weather::{
    ClimateProfile, EnvError, FrontKind, RegionId, SeasonCalendar, SeasonTable, WeatherFront,
    WeatherGrid, WeatherGridDesc, WeatherKind, WeatherOverride, WeatherState, WorldClock,
    FRONT_FADE_S, FRONT_RADIUS_MAX_M, FRONT_RADIUS_MIN_M, MAX_FRONTS, RANK_CINEMATIC, RANK_MATCH,
    RANK_MISSION, RANK_SIM,
};

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

/// A climate where it is always clear, so whatever else shows came from a front or an override.
fn always_clear() -> ClimateProfile {
    let mut row = [0.0; 8];
    row[WeatherKind::Clear.index()] = 1.0;
    ClimateProfile {
        probabilities: SeasonTable::uniform(row),
        ..ClimateProfile::temperate()
    }
}

/// An 8 by 8 grid of 2,048 m regions centred on the origin, under a clear sky, started at noon.
fn clear_grid() -> (WeatherGrid, WorldClock, SeasonCalendar) {
    let mut grid =
        WeatherGrid::new(WeatherGridDesc::centred(8, 8, 2048, 4), always_clear()).unwrap();
    let clock = WorldClock::at(0, 100, 12.0);
    let calendar = SeasonCalendar::default();
    grid.update(&clock, &calendar);
    (grid, clock, calendar)
}

fn step(grid: &mut WeatherGrid, clock: &mut WorldClock, calendar: &SeasonCalendar, seconds: f64) {
    clock.set_seconds(clock.game_seconds + seconds);
    grid.update(clock, calendar);
}

#[test]
fn a_front_falls_off_from_its_centre_to_its_rim() {
    let mut front = WeatherFront::new(FrontKind::StormCell, at(0.0, 0.0), Vec3::ZERO, 8_000.0);
    // Newly spawned: still building.
    assert_eq!(front.weight_at(0.0), 0.0);
    front.age_s = FRONT_FADE_S / 2.0;
    assert!((front.weight_at(0.0) - 0.5).abs() < 1e-6);
    front.age_s = FRONT_FADE_S * 3.0;
    assert_eq!(front.weight_at(0.0), 1.0);
    assert!((front.weight_at(4_000.0) - 0.5).abs() < 1e-6);
    assert_eq!(front.weight_at(8_000.0), 0.0);
    assert_eq!(front.weight_at(20_000.0), 0.0);
    assert_eq!(front.weight_at(f64::NAN), 0.0);
    let mut last = 1.0;
    for step in 1..=40 {
        let w = front.weight_at(f64::from(step) * 200.0);
        assert!(w <= last);
        last = w;
    }
    // A front with a lifetime fades out before it ends.
    let mut dying = front.with_lifetime(10_000.0);
    dying.age_s = 10_000.0 - FRONT_FADE_S / 4.0;
    assert!((dying.weight_at(0.0) - 0.25).abs() < 1e-4);
    // Every kind carries weather.
    for kind in FrontKind::ALL {
        let profile = kind.profile();
        assert!(profile.intensity > 0.0 && profile.kind != WeatherKind::Clear);
    }
    assert!(FrontKind::Cold.temperature_delta_c() < 0.0);
    assert!(FrontKind::Warm.temperature_delta_c() > 0.0);
}

#[test]
fn a_front_overwrites_the_regions_under_it_with_falloff() {
    let (mut grid, mut clock, calendar) = clear_grid();
    let before = grid.sample(at(1024.0, 1024.0));
    assert_eq!(before.kind, WeatherKind::Clear);
    // A still storm cell centred on a region's centre.
    let centre = grid
        .region_centre(grid.region_at(at(1024.0, 1024.0)))
        .unwrap();
    let id = grid
        .spawn_front(WeatherFront::new(
            FrontKind::StormCell,
            centre,
            Vec3::ZERO,
            6_000.0,
        ))
        .unwrap();
    // It builds over the fade time rather than snapping in.
    assert_eq!(grid.sample(centre).kind, WeatherKind::Clear);
    step(
        &mut grid,
        &mut clock,
        &calendar,
        f64::from(FRONT_FADE_S) / 4.0,
    );
    let building = grid.sample(centre);
    assert!(building.precip_mm_per_h > 0.0);
    step(&mut grid, &mut clock, &calendar, f64::from(FRONT_FADE_S));
    let full = grid.sample(centre);
    let profile = FrontKind::StormCell.profile();
    assert_eq!(full.kind, WeatherKind::Storm);
    assert!(building.precip_mm_per_h < full.precip_mm_per_h);
    assert!((full.precip_mm_per_h - profile.precip_mm_per_h).abs() < 1e-3);
    assert!((full.lightning_per_min - profile.lightning_per_min).abs() < 1e-4);
    // Colder than the same hour without it: the storm's own drop and the front's.
    assert!(full.temperature_c < before.temperature_c - 4.0);
    // Rain thins toward the rim, and past it the sky is as it was.
    let mut last = full.precip_mm_per_h;
    for cells in 1..=4 {
        let p = grid
            .sample(at(centre.0.x + 2048.0 * f64::from(cells), centre.0.z))
            .precip_mm_per_h;
        assert!(p <= last, "{cells} cells out: {p} > {last}");
        last = p;
    }
    assert_eq!(last, 0.0);
    let far = grid.sample(at(centre.0.x - 7.0 * 2048.0, centre.0.z));
    assert_eq!((far.kind, far.precip_mm_per_h), (WeatherKind::Clear, 0.0));
    // The chain underneath is untouched.
    let region = grid.region_at(centre);
    assert_eq!(grid.region_base(region).unwrap().kind, WeatherKind::Clear);
    assert_eq!(grid.front(id).unwrap().age_s, FRONT_FADE_S * 1.25);
    // Despawned, the weather is the chain's again.
    assert!(grid.despawn_front(id));
    assert!(!grid.despawn_front(id));
    assert_eq!(grid.sample(centre).kind, WeatherKind::Clear);
}

/// The gate: a front crosses the map, rains on the regions in its path as it passes, leaves
/// the grid and despawns.
#[test]
fn a_front_crosses_the_map_then_leaves_and_despawns() {
    let (mut grid, mut clock, calendar) = clear_grid();
    // The grid spans ±8,192 m. Start west of it, moving east at 20 m/s.
    let start = at(-8_192.0 - 5_000.0 - 500.0, 0.0);
    let id = grid
        .spawn_front(WeatherFront::new(
            FrontKind::Cold,
            start,
            Vec3::new(20.0, 0.0, 0.0),
            5_000.0,
        ))
        .unwrap();
    // Off the grid but closing in: it is kept.
    step(&mut grid, &mut clock, &calendar, 10.0);
    assert!(grid.front(id).is_some());
    let west = at(-7_168.0, 0.0);
    let east = at(7_168.0, 0.0);
    let (mut west_peak, mut east_peak) = (0.0f32, 0.0f32);
    let (mut west_peak_t, mut east_peak_t) = (0.0f64, 0.0f64);
    let mut gone_at = None;
    for second in (10..=2_400).step_by(10) {
        step(&mut grid, &mut clock, &calendar, 10.0);
        let t = f64::from(second) + 10.0;
        match grid.front(id) {
            Some(front) => {
                // Position is the start plus velocity times age.
                assert!((front.centre.0.x - (start.0.x + 20.0 * t)).abs() < 1e-6);
                assert!((f64::from(front.age_s) - t).abs() < 1e-2);
            }
            None => {
                gone_at.get_or_insert(t);
            }
        }
        let (w, e) = (
            grid.sample(west).precip_mm_per_h,
            grid.sample(east).precip_mm_per_h,
        );
        if w > west_peak {
            (west_peak, west_peak_t) = (w, t);
        }
        if e > east_peak {
            (east_peak, east_peak_t) = (e, t);
        }
    }
    // It rained on both sides, on the west first.
    assert!(
        west_peak > 3.0 && east_peak > 3.0,
        "{west_peak} {east_peak}"
    );
    assert!(west_peak_t + 300.0 < east_peak_t);
    // It left: its footprint cleared the east edge at (8,192 + 5,000 + 13,692) / 20 s.
    let expected = (8_192.0 + 5_000.0 + 13_692.0) / 20.0;
    let gone_at = gone_at.expect("the front should have despawned");
    assert!(
        (gone_at - expected).abs() <= 10.0,
        "{gone_at} vs {expected}"
    );
    assert_eq!(grid.fronts().count(), 0);
    assert_eq!(grid.sample(east).precip_mm_per_h, 0.0);
}

#[test]
fn fronts_that_miss_or_expire_are_dropped_and_bad_ones_refused() {
    let (mut grid, mut clock, calendar) = clear_grid();
    // Off the grid and moving away: gone at the next update.
    let leaving = grid
        .spawn_front(WeatherFront::new(
            FrontKind::Warm,
            at(40_000.0, 0.0),
            Vec3::new(5.0, 0.0, 0.0),
            3_000.0,
        ))
        .unwrap();
    // Off the grid and still: it will never arrive.
    let parked = grid
        .spawn_front(WeatherFront::new(
            FrontKind::Warm,
            at(0.0, 60_000.0),
            Vec3::ZERO,
            3_000.0,
        ))
        .unwrap();
    // On the grid with a lifetime.
    let brief = grid
        .spawn_front(
            WeatherFront::new(FrontKind::FogBank, at(0.0, 0.0), Vec3::ZERO, 4_000.0)
                .with_lifetime(1_800.0),
        )
        .unwrap();
    step(&mut grid, &mut clock, &calendar, 1.0);
    assert!(grid.front(leaving).is_none() && grid.front(parked).is_none());
    assert!(grid.front(brief).is_some());
    step(&mut grid, &mut clock, &calendar, 900.0);
    assert!(grid.sample(at(0.0, 0.0)).fog_density > 0.3);
    step(&mut grid, &mut clock, &calendar, 899.5);
    assert!(grid.front(brief).is_none());
    assert_eq!(grid.sample(at(0.0, 0.0)).fog_density, 0.0);

    // Radius is held to its range; lifetime and age are cleaned.
    let small = grid
        .spawn_front(WeatherFront {
            age_s: 999.0,
            lifetime_s: f32::NAN,
            ..WeatherFront::new(FrontKind::Warm, at(0.0, 0.0), Vec3::ZERO, 10.0)
        })
        .unwrap();
    let front = *grid.front(small).unwrap();
    assert_eq!(
        (front.radius_m, front.age_s, front.lifetime_s),
        (FRONT_RADIUS_MIN_M, 0.0, 0.0)
    );
    let big = grid
        .spawn_front(WeatherFront::new(
            FrontKind::Warm,
            at(0.0, 0.0),
            Vec3::ZERO,
            1.0e9,
        ))
        .unwrap();
    assert_eq!(grid.front(big).unwrap().radius_m, FRONT_RADIUS_MAX_M);
    for bad in [
        WeatherFront::new(FrontKind::Warm, at(f64::NAN, 0.0), Vec3::ZERO, 3_000.0),
        WeatherFront::new(
            FrontKind::Warm,
            at(0.0, 0.0),
            Vec3::new(f32::INFINITY, 0.0, 0.0),
            3_000.0,
        ),
        WeatherFront::new(FrontKind::Warm, at(0.0, 0.0), Vec3::ZERO, f32::NAN),
    ] {
        assert!(matches!(grid.spawn_front(bad), Err(EnvError::BadFront(_))));
    }
    // The cap.
    while grid.fronts().count() < MAX_FRONTS {
        grid.spawn_front(WeatherFront::new(
            FrontKind::Warm,
            at(0.0, 0.0),
            Vec3::ZERO,
            3_000.0,
        ))
        .unwrap();
    }
    assert!(matches!(
        grid.spawn_front(WeatherFront::new(
            FrontKind::Warm,
            at(0.0, 0.0),
            Vec3::ZERO,
            3_000.0
        )),
        Err(EnvError::TooManyFronts(MAX_FRONTS))
    ));
    // Ids are in spawn order and never reused.
    let ids: Vec<u32> = grid.fronts().map(|(id, _)| id.0).collect();
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(ids[0] > brief.0);
}

#[test]
fn two_fronts_blend_in_spawn_order_and_do_not_depend_on_update_rate() {
    let run = |step_s: f64| {
        let (mut grid, mut clock, calendar) = clear_grid();
        grid.spawn_front(WeatherFront::new(
            FrontKind::StormCell,
            at(-6_000.0, -1_000.0),
            Vec3::new(8.0, 0.0, 1.0),
            7_000.0,
        ))
        .unwrap();
        grid.spawn_front(WeatherFront::new(
            FrontKind::FogBank,
            at(5_000.0, 2_000.0),
            Vec3::new(-6.0, 0.0, 0.0),
            6_000.0,
        ))
        .unwrap();
        let mut left = 1_200.0f64;
        while left > 0.0 {
            let dt = step_s.min(left);
            step(&mut grid, &mut clock, &calendar, dt);
            left -= dt;
        }
        (0..grid.region_count())
            .map(|i| grid.region_state(RegionId(i)).unwrap())
            .collect::<Vec<_>>()
    };
    let fine = run(0.25);
    let coarse = run(400.0);
    let mut both = 0;
    for (a, b) in fine.iter().zip(&coarse) {
        // Positions are sums of velocity times dt, so they agree to rounding, not to the bit.
        assert!((a.precip_mm_per_h - b.precip_mm_per_h).abs() < 1e-2);
        assert!((a.fog_density - b.fog_density).abs() < 1e-3);
        if a.precip_mm_per_h > 1.0 && a.fog_density > 0.3 {
            both += 1;
        }
    }
    assert!(both > 0, "the two fronts should overlap somewhere");
}

fn rain() -> WeatherState {
    WeatherState::of_kind(WeatherKind::Rain, 0.7, 12.0, 0.6)
}

fn fog() -> WeatherState {
    WeatherState::of_kind(WeatherKind::Fog, 1.0, 5.0, 0.9)
}

fn snow() -> WeatherState {
    WeatherState::of_kind(WeatherKind::Snow, 0.5, -3.0, 0.7)
}

/// The gate: cinematic beats mission beats match beats the simulation.
#[test]
fn the_highest_rank_override_wins() {
    let (mut grid, _, _) = clear_grid();
    let here = RegionId(27);
    let elsewhere = RegionId(3);
    let show = |grid: &WeatherGrid, id: RegionId| grid.region_state(id).unwrap();
    const {
        assert!(RANK_SIM < RANK_MATCH && RANK_MATCH < RANK_MISSION && RANK_MISSION < RANK_CINEMATIC)
    };
    assert_eq!(show(&grid, here).kind, WeatherKind::Clear);
    assert!(grid.winning_override(here).is_none());

    // Pushed out of rank order on purpose: the rank decides, not the order.
    let cinematic = grid.push_override(WeatherOverride::world(RANK_CINEMATIC, snow()));
    let match_rules = grid.push_override(WeatherOverride::world(RANK_MATCH, rain()));
    let mission = grid.push_override(WeatherOverride::region(RANK_MISSION, here, fog()));
    assert_eq!(grid.overrides().count(), 3);
    assert_eq!(show(&grid, here), snow());
    assert_eq!(show(&grid, elsewhere), snow());
    // The whole state shows, temperature too, and sampling blends overridden regions.
    assert_eq!(grid.sample(grid.region_centre(here).unwrap()), snow());

    grid.pop_override(cinematic);
    assert_eq!(show(&grid, here), fog()); // mission beats match
    assert_eq!(show(&grid, elsewhere), rain()); // the mission covers one region only
    grid.pop_override(mission);
    assert_eq!(show(&grid, here), rain()); // match beats the simulation
    grid.pop_override(match_rules);
    assert_eq!(show(&grid, here).kind, WeatherKind::Clear);
    grid.pop_override(match_rules); // already gone: ignored
    assert_eq!(grid.overrides().count(), 0);

    // An override at the simulation's rank still shows over the chain; equal ranks go to
    // the later push.
    let first = grid.push_override(WeatherOverride::world(RANK_SIM, rain()));
    assert_eq!(show(&grid, here), rain());
    let second = grid.push_override(WeatherOverride::region(RANK_SIM, here, fog()));
    assert_eq!(show(&grid, here), fog());
    assert_eq!(show(&grid, elsewhere), rain());
    let third = grid.push_override(WeatherOverride::world(RANK_SIM, snow()));
    assert_eq!(show(&grid, here), snow());
    grid.pop_override(third);
    grid.pop_override(first);
    assert_eq!(show(&grid, here), fog());
    assert_eq!(show(&grid, elsewhere).kind, WeatherKind::Clear);
    grid.pop_override(second);

    // An override beats a front, and its values are cleaned.
    let centre = grid.region_centre(here).unwrap();
    let mut clock = WorldClock::new(grid.now_s(), 1.0);
    grid.spawn_front(WeatherFront::new(
        FrontKind::StormCell,
        centre,
        Vec3::ZERO,
        5_000.0,
    ))
    .unwrap();
    step(&mut grid, &mut clock, &SeasonCalendar::default(), 2_000.0);
    assert_eq!(show(&grid, here).kind, WeatherKind::Storm);
    let dirty = WeatherState {
        fog_density: 7.0,
        ..fog()
    };
    grid.push_override(WeatherOverride::region(RANK_MATCH, here, dirty));
    assert_eq!(show(&grid, here).fog_density, 1.0);
    assert_eq!(show(&grid, here).lightning_per_min, 0.0);
}

#[test]
fn a_holding_override_stops_the_chain_underneath() {
    let calendar = SeasonCalendar::default();
    let make = || {
        let mut grid = WeatherGrid::new(
            WeatherGridDesc::centred(4, 4, 2048, 21),
            ClimateProfile::temperate(),
        )
        .unwrap();
        let clock = WorldClock::at(0, 120, 6.0);
        grid.update(&clock, &calendar);
        (grid, clock)
    };
    let held = RegionId(5);
    let free = RegionId(6);

    // Without a hold the chain keeps changing under the override.
    let (mut running, mut clock) = make();
    let over = running.push_override(WeatherOverride::world(RANK_MISSION, fog()));
    step(&mut running, &mut clock, &calendar, 2.0 * 86_400.0);
    assert!(running.decisions_taken() > 50);
    assert_eq!(running.region_state(held).unwrap(), fog());
    running.pop_override(over);
    // Popped, it shows what the chain got to: the same as a grid that never had it.
    let (mut plain, mut plain_clock) = make();
    step(&mut plain, &mut plain_clock, &calendar, 2.0 * 86_400.0);
    assert_eq!(running.region_state(held), plain.region_state(held));

    // With a hold on one region, that region takes no decision; the others carry on.
    let (mut grid, mut clock) = make();
    let before = grid.region_forecast(held).unwrap();
    let base_before = grid.region_base(held).unwrap();
    let over = grid.push_override(WeatherOverride::region(RANK_MISSION, held, fog()).holding());
    step(&mut grid, &mut clock, &calendar, 2.0 * 86_400.0);
    assert_eq!(grid.region_forecast(held).unwrap(), before);
    assert_ne!(
        grid.region_forecast(free).unwrap().1,
        plain_forecast_start(&make, free)
    );
    assert_eq!(grid.region_state(held).unwrap(), fog());
    // The look underneath is where it was (its temperature follows the hour).
    let base_now = grid.region_base(held).unwrap();
    assert_eq!(
        (
            base_now.kind,
            base_now.cloud_cover,
            base_now.precip_mm_per_h
        ),
        (
            base_before.kind,
            base_before.cloud_cover,
            base_before.precip_mm_per_h
        )
    );
    // A second hold keeps it held when the first pops.
    let second = grid.push_override(WeatherOverride::world(RANK_MATCH, rain()).holding());
    grid.pop_override(over);
    step(&mut grid, &mut clock, &calendar, 3_600.0);
    assert_eq!(grid.region_forecast(held).unwrap(), before);
    // Free again: the overdue decision is taken at the next update, and the chain carries
    // on from the weather it was holding.
    grid.pop_override(second);
    let taken = grid.decisions_taken();
    step(&mut grid, &mut clock, &calendar, 1.0);
    assert!(grid.decisions_taken() > taken);
    let after = grid.region_forecast(held).unwrap();
    assert!(after.1 > clock.game_seconds);
    assert!(before.0.leads_to(after.0));
}

/// The first decision time of a region in a fresh grid.
fn plain_forecast_start(make: &dyn Fn() -> (WeatherGrid, WorldClock), region: RegionId) -> f64 {
    make().0.region_forecast(region).unwrap().1
}
