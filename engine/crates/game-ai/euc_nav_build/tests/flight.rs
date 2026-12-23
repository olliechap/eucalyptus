//! Flying agents (NAV-26): flight volumes baked from collision, ways through them against a
//! fine-grid reference, and crowds of flyers that chase, hover over, avoid and swoop.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_kernel::{JobMode, JobSystem};
use euc_math::{Aabb, DVec3, Rng, StreamId, Vec3, WorldPos};
use euc_nav::*;
use euc_nav_build::*;

const DT: f32 = 1.0 / 60.0;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn bake(input: &NavInput, headroom_m: f32) -> Arc<FlightVolume> {
    let config = FlightBuildConfig {
        headroom_m,
        ..FlightBuildConfig::default()
    };
    Arc::new(bake_flight(input, WorldPos::ORIGIN, &config).unwrap())
}

fn floor(x: f32, z: f32) -> NavInput {
    let mut input = NavInput::default();
    input.geometry.add_floor(0.0, 0.0, x, z, 0.0);
    input
}

/// A town 64 m square: blocks of different heights, an arch, a wall with a window, and a tower
/// taller than the sky so that some of it must be flown round.
fn town(seed: u64) -> NavInput {
    let mut input = floor(64.0, 64.0);
    let g = &mut input.geometry;
    let mut rng = Rng::stream(seed, StreamId::from_name("flight town"));
    for bz in 0..4 {
        for bx in 0..4 {
            let (x, z) = (4.0 + bx as f32 * 15.0, 4.0 + bz as f32 * 15.0);
            let (w, d) = (5.0 + rng.f32() * 6.0, 5.0 + rng.f32() * 6.0);
            let h = if rng.f32() < 0.3 {
                40.0
            } else {
                3.0 + rng.f32() * 9.0
            };
            g.add_box(v(x, 0.0, z), v(x + w, h, z + d));
        }
    }
    // A wall right across, with one window.
    g.add_box(v(0.0, 0.0, 33.0), v(30.0, 40.0, 33.4));
    g.add_box(v(33.0, 0.0, 33.0), v(64.0, 40.0, 33.4));
    g.add_box(v(30.0, 0.0, 33.0), v(33.0, 2.0, 33.4));
    g.add_box(v(30.0, 5.0, 33.0), v(33.0, 40.0, 33.4));
    input
}

fn spots(volume: &FlightVolume, seed: u64, n: usize, top: f32) -> Vec<WorldPos> {
    let mut rng = Rng::stream(seed, StreamId::from_name("flight spots"));
    let main = volume.space(wp(1.0, 14.0, 1.0)).unwrap();
    let mut out = Vec::new();
    while out.len() < n {
        let p =
            WorldPos::ORIGIN.offset(v(rng.f32() * 64.0, 0.5 + rng.f32() * top, rng.f32() * 64.0));
        if volume.space(p) == Some(main) {
            out.push(p);
        }
    }
    out
}

fn way(volume: &FlightVolume, a: WorldPos, b: WorldPos) -> (FlightSearchStatus, Vec<WorldPos>) {
    let mut search = FlightSearch::default();
    search.begin(volume, a, b, usize::MAX);
    search.step(volume, usize::MAX);
    (search.status(), search.path().to_vec())
}

fn length(path: &[WorldPos]) -> f64 {
    path.windows(2).map(|w| w[0].distance(w[1])).sum()
}

/// True when a ball of `radius` at `p` touches a triangle of the input.
fn touches(input: &NavInput, p: WorldPos, radius: f32) -> bool {
    let p = p.relative_to(WorldPos::ORIGIN);
    let g = &input.geometry;
    g.triangles.iter().any(|t| {
        let [a, b, c] = t.map(|i| g.vertices[i as usize]);
        // The boxes and floors here are axis-aligned rectangles, so each triangle's box is flat
        // and half of it; the other half is the next triangle's.
        let near = |p: f32, a: f32, b: f32, c: f32| {
            (a.min(b).min(c) - p).max(p - a.max(b).max(c)).max(0.0)
        };
        let d = v(
            near(p.x, a.x, b.x, c.x),
            near(p.y, a.y, b.y, c.y),
            near(p.z, a.z, b.z, c.z),
        );
        d.length() < radius
    })
}

/// The shortest way over a grid of voxel centres with any-angle steps (Theta*): near enough the
/// true shortest to measure against.
fn reference(volume: &FlightVolume, a: WorldPos, b: WorldPos) -> f64 {
    let cell = |p: WorldPos| [p.0.x, p.0.y, p.0.z].map(|c| (c / 0.5).floor() as i32);
    let mid = |c: [i32; 3]| {
        let m = c.map(|c| f64::from(c) * 0.5 + 0.25);
        wp(m[0], m[1], m[2])
    };
    let (start, goal) = (cell(a), cell(b));
    let place = |c| {
        if c == start {
            a
        } else if c == goal {
            b
        } else {
            mid(c)
        }
    };
    let (_, far) = volume.bounds();
    let dims = [far.0.x, far.0.y, far.0.z].map(|c| (c / 0.5).ceil() as i32 + 2);
    let slot = |c: [i32; 3]| (((c[2] + 1) * dims[1] + c[1] + 1) * dims[0] + c[0] + 1) as usize;
    let count = dims.iter().map(|&d| d as usize + 1).product();
    let mut best = vec![(f64::INFINITY, start, false); count];
    let mut open = std::collections::BTreeSet::new();
    let key = |f: f64| (f * 1e6) as u64;
    best[slot(start)].0 = 0.0;
    open.insert((key(a.distance(b)), start));
    while let Some((_, at)) = open.pop_first() {
        let (cost, parent, closed) = &mut best[slot(at)];
        if std::mem::replace(closed, true) {
            continue;
        }
        let (cost, parent) = (*cost, *parent);
        if at == goal {
            return cost;
        }
        for k in 0..27 {
            let d = [k % 3 - 1, k / 3 % 3 - 1, k / 9 - 1];
            let n = [at[0] + d[0], at[1] + d[1], at[2] + d[2]];
            if n == at || !volume.is_open(place(n)) || best[slot(n)].2 {
                continue;
            }
            let through = best[slot(parent)].0 + place(parent).distance(place(n));
            if through >= best[slot(n)].0 {
                continue;
            }
            let (from, total) = if volume.line_of_sight(place(parent), place(n)) {
                (parent, through)
            } else {
                (at, cost + place(at).distance(place(n)))
            };
            if total < best[slot(n)].0
                && (from == parent || volume.line_of_sight(place(at), place(n)))
            {
                best[slot(n)] = (total, from, false);
                open.insert((key(total + place(n).distance(b)), n));
            }
        }
    }
    f64::INFINITY
}

#[test]
fn ways_are_short_clear_and_always_found() {
    let (mut ratios, mut nodes) = (Vec::new(), Vec::new());
    for seed in 0..3 {
        let input = town(seed);
        let volume = bake(&input, 0.0);
        let spots = spots(&volume, seed, 20, 12.0);
        for pair in spots.chunks(2) {
            let (a, b) = (pair[0], pair[1]);
            let mut search = FlightSearch::default();
            search.begin(&volume, a, b, usize::MAX);
            nodes.push(search.step(&volume, usize::MAX));
            assert_eq!(search.status(), FlightSearchStatus::Found, "{a:?} {b:?}");
            let path = search.path();
            assert!(path[0].distance(a) < 1e-6 && path[path.len() - 1].distance(b) < 1e-6);
            for leg in path.windows(2) {
                assert!(volume.line_of_sight(leg[0], leg[1]));
                let along = leg[1].relative_to(leg[0]);
                let steps = (along.length() / 0.1).ceil().max(1.0);
                for i in 0..=steps as usize {
                    let p = leg[0].offset(along * (i as f32 / steps));
                    assert!(volume.is_open(p) && !touches(&input, p, 0.4), "{p:?}");
                }
            }
            ratios.push(length(path) / reference(&volume, a, b));
        }
    }
    ratios.sort_by(f64::total_cmp);
    nodes.sort_unstable();
    let at = |q: f64| ratios[((ratios.len() - 1) as f64 * q) as usize];
    println!(
        "length against the reference: median {:.3}, 95% {:.3}, worst {:.3}; nodes median {}, worst {}",
        at(0.5),
        at(0.95),
        at(1.0),
        nodes[nodes.len() / 2],
        nodes[nodes.len() - 1]
    );
    assert!(at(0.95) <= 1.15, "95%: {}", at(0.95));
    assert!(at(1.0) <= 1.5, "worst: {}", at(1.0));
}

#[test]
fn volumes_know_what_is_solid_open_and_out_of_reach() {
    let mut input = floor(32.0, 32.0);
    // A closed room, 6 m inside.
    input
        .geometry
        .add_box(v(10.0, 0.0, 10.0), v(16.0, 6.0, 16.0));
    let volume = bake(&input, 10.0);
    let (outside, inside) = (wp(5.0, 3.0, 5.0), wp(13.0, 3.0, 13.0));
    assert!(volume.is_open(outside) && volume.is_open(inside));
    assert_ne!(volume.space(outside), volume.space(inside));
    assert_eq!(
        way(&volume, outside, inside).0,
        FlightSearchStatus::Failed(FlightFailure::Unreachable)
    );
    // The floor, the walls, and everything past the bounds.
    for p in [
        wp(5.0, 0.2, 5.0),
        wp(9.8, 3.0, 13.0),
        wp(-0.1, 5.0, 5.0),
        wp(5.0, 40.0, 5.0),
        wp(f64::NAN, 1.0, 1.0),
    ] {
        assert!(!volume.is_open(p), "{p:?}");
    }
    let (lo, hi) = volume.bounds();
    assert_eq!((lo, hi), (wp(0.0, 0.0, 0.0), wp(32.0, 16.0, 32.0)));
    // A point on the floor snaps up; one too deep in nothing at all.
    let up = volume.nearest_open(wp(5.0, 0.0, 5.0), 2.0, None).unwrap();
    assert!(
        up.0.y >= 0.5 && up.0.y < 1.1 && (up.0.x - 5.0).abs() < 0.02,
        "{up:?}"
    );
    assert_eq!(volume.nearest_open(wp(5.0, -9.0, 5.0), 2.0, None), None);
    // Rising stops under a ceiling, and at the height asked for in the open.
    let top = volume.rise(inside, 20.0).unwrap().0.y;
    assert!((4.9..5.6).contains(&top), "{top}");
    assert!((volume.rise(outside, 4.0).unwrap().0.y - 7.0).abs() < 1e-6);
    assert_eq!(volume.rise(wp(5.0, 0.1, 5.0), 4.0), None);
}

#[test]
fn bad_bakes_are_refused() {
    let input = floor(8.0, 8.0);
    let run = |config: FlightBuildConfig| bake_flight(&input, WorldPos::ORIGIN, &config);
    let base = FlightBuildConfig::default();
    for (voxel_size_m, clearance_m) in [(0.0, 0.4), (f32::NAN, 0.4), (0.5, -1.0)] {
        let config = FlightBuildConfig {
            voxel_size_m,
            clearance_m,
            ..base
        };
        assert!(matches!(run(config), Err(NavError::BadConfig(_))));
    }
    let config = FlightBuildConfig {
        max_bricks: 1,
        ..base
    };
    assert!(matches!(run(config), Err(NavError::TooLarge(_))));
    assert_eq!(
        bake_flight(&NavInput::default(), WorldPos::ORIGIN, &base),
        Err(NavError::EmptyGeometry)
    );
    // Explicit bounds hold however far the geometry goes, and the same input bakes the same.
    let mut wide = floor(900.0, 900.0);
    wide.geometry
        .add_box(v(20.0, 0.0, 20.0), v(24.0, 4.0, 24.0));
    let config = FlightBuildConfig {
        bounds: Some(Aabb::from_min_max(v(10.0, 0.0, 10.0), v(40.0, 12.0, 40.0))),
        ..base
    };
    let origin = wp(5000.0, 10.0, -7000.0);
    let volume = bake_flight(&wide, origin, &config).unwrap();
    assert_eq!(volume.bounds().0, wp(5010.0, 10.0, -6990.0));
    assert!(volume.is_open(wp(5012.0, 13.0, -6985.0)));
    assert!(!volume.is_open(wp(5022.0, 13.9, -6978.0)));
    assert_eq!(volume, bake_flight(&wide, origin, &config).unwrap());
}

struct Sky {
    crowd: FlightCrowd,
    ids: Vec<FlyerId>,
    events: Vec<FlightEvent>,
}

impl Sky {
    fn new(volume: &Arc<FlightVolume>, config: FlightConfig) -> Self {
        Self {
            crowd: FlightCrowd::new(volume.clone(), config),
            ids: Vec::new(),
            events: Vec::new(),
        }
    }

    fn with(volume: &Arc<FlightVolume>, at: &[WorldPos]) -> Self {
        let mut sky = Self::new(volume, FlightConfig::default());
        for p in at {
            sky.add(*p, FlyerParams::default());
        }
        sky
    }

    fn add(&mut self, at: WorldPos, params: FlyerParams) -> FlyerId {
        let id = self.crowd.add_agent(at, params).unwrap();
        self.ids.push(id);
        id
    }

    fn step(&mut self, dt: f32) {
        self.crowd.update(dt);
        self.events.extend(self.crowd.drain_events());
        for (id, f) in self.crowd.agents() {
            assert!(
                self.crowd.volume().is_open(f.position()),
                "{id:?} in a solid"
            );
        }
    }

    fn run(&mut self, seconds: f32) {
        for _ in 0..(seconds / DT).round() as usize {
            self.step(DT);
        }
    }

    fn at(&self, i: usize) -> WorldPos {
        self.crowd.agent(self.ids[i]).unwrap().position()
    }

    fn state(&self, i: usize) -> FlyerState {
        self.crowd.agent(self.ids[i]).unwrap().state()
    }

    fn target(&mut self, i: usize, target: FlightTarget) {
        self.crowd.set_target(self.ids[i], target).unwrap();
    }

    fn arrivals(&self) -> usize {
        self.count(|e| matches!(e, FlightEvent::Arrived { .. }))
    }

    fn count(&self, f: impl Fn(&FlightEvent) -> bool) -> usize {
        self.events.iter().filter(|e| f(e)).count()
    }
}

#[test]
fn a_flyer_finds_the_window_and_hovers_at_its_height() {
    let input = town(1);
    let volume = bake(&input, 0.0);
    let mut sky = Sky::with(&volume, &[wp(15.0, 3.0, 31.0)]);
    let player = wp(17.0, 0.0, 36.0);
    let target = FlightTarget::Above {
        point: player,
        height_m: 1.5,
    };
    sky.target(0, target);
    let mut touched = false;
    for _ in 0..900 {
        sky.step(DT);
        touched |= touches(&input, sky.at(0), 0.4);
        // Setting the same target again changes nothing.
        sky.target(0, target);
    }
    assert!(!touched, "it touched a wall");
    assert_eq!(sky.state(0), FlyerState::Arrived);
    assert!(
        sky.at(0).distance(wp(17.0, 1.5, 36.0)) < 0.8,
        "{:?}",
        sky.at(0)
    );
    assert_eq!(sky.arrivals(), 1);
    assert_eq!(
        sky.count(|e| matches!(e, FlightEvent::PathReady { partial: false, .. })),
        1
    );
}

#[test]
fn height_stops_at_a_ceiling_and_never_goes_through_a_roof() {
    let mut input = floor(40.0, 20.0);
    // A roof on posts, open at the sides, 4 m up.
    input
        .geometry
        .add_box(v(20.0, 4.0, 2.0), v(36.0, 4.5, 18.0));
    let volume = bake(&input, 20.0);
    let mut sky = Sky::with(&volume, &[wp(4.0, 2.0, 10.0)]);
    let above = |x: f64| FlightTarget::Above {
        point: wp(x, 0.0, 10.0),
        height_m: 8.0,
    };
    sky.target(0, above(12.0));
    sky.run(4.0);
    assert!((sky.at(0).0.y - 8.0).abs() < 0.6, "{:?}", sky.at(0));
    sky.target(0, above(28.0));
    sky.run(8.0);
    let at = sky.at(0);
    assert!(
        (at.0.x - 28.0).abs() < 0.6 && at.0.y > 2.5 && at.0.y < 3.7,
        "{at:?}"
    );
}

#[test]
fn goals_on_floors_walls_and_in_solids_resolve() {
    let mut input = floor(32.0, 32.0);
    // A solid box: its inside is open space nothing can get to.
    input
        .geometry
        .add_box(v(10.0, 0.0, 10.0), v(16.0, 6.0, 16.0));
    let volume = bake(&input, 10.0);
    let start = wp(4.0, 3.0, 13.0);
    let arrives = |goal: WorldPos| {
        let mut sky = Sky::with(&volume, &[start]);
        sky.target(0, FlightTarget::Point(goal));
        sky.run(8.0);
        (sky.state(0), sky.at(0), sky.events.clone())
    };
    // On the floor, against the near wall, against the far wall, and just inside a wall.
    for goal in [
        wp(6.0, 0.0, 20.0),
        wp(10.0, 3.0, 13.0),
        wp(16.0, 1.0, 13.0),
        wp(13.0, 6.0, 13.0),
    ] {
        let (state, at, _) = arrives(goal);
        assert_eq!(state, FlyerState::Arrived, "{goal:?}: {at:?}");
        assert!(at.distance(goal) < 2.0, "{goal:?}: {at:?}");
    }
    for (goal, failure) in [
        (wp(13.0, 3.0, 13.0), FlightFailure::Unreachable),
        (wp(5.0, 60.0, 5.0), FlightFailure::NoGoal),
    ] {
        let (state, at, events) = arrives(goal);
        assert_eq!(state, FlyerState::Failed(failure));
        assert!(at.distance(start) < 1e-3, "it hovers");
        assert_eq!(events.len(), 1, "told once: {events:?}");
    }
}

#[test]
fn oversized_flyers_and_bad_places_are_refused() {
    let volume = bake(&floor(16.0, 16.0), 8.0);
    let mut crowd = FlightCrowd::new(volume.clone(), FlightConfig::default());
    let big = FlyerParams {
        radius_m: 0.6,
        ..FlyerParams::default()
    };
    let up = wp(8.0, 4.0, 8.0);
    assert!(matches!(
        crowd.add_agent(up, big),
        Err(NavError::FlyerTooLarge { .. })
    ));
    let plain = FlyerParams::default();
    assert_eq!(
        crowd.add_agent(wp(8.0, 40.0, 8.0), plain),
        Err(NavError::NoOpenSpace)
    );
    let id = crowd.add_agent(up, plain).unwrap();
    assert!(crowd.set_params(id, big).is_err());
    assert_eq!(
        crowd.teleport(id, wp(8.0, 40.0, 8.0)),
        Err(NavError::NoOpenSpace)
    );
    // A volume with less room than it needs is refused too.
    let tight = FlightBuildConfig {
        clearance_m: 0.2,
        ..FlightBuildConfig::default()
    };
    let tight = bake_flight(&floor(16.0, 16.0), WorldPos::ORIGIN, &tight).unwrap();
    assert!(crowd.set_volume(Arc::new(tight)).is_err());
    assert!(Arc::ptr_eq(crowd.volume(), &volume));
    crowd.remove_agent(id).unwrap();
    assert_eq!(crowd.remove_agent(id), Err(NavError::UnknownFlyer(id)));
    assert!(!crowd.swoop(id, dive_at(up)));
}

fn dive_at(at: WorldPos) -> Swoop {
    Swoop {
        at,
        speed_mps: 12.0,
        strike_m: 1.0,
    }
}

const STRUCK: fn(&FlightEvent) -> bool = |e| matches!(e, FlightEvent::SwoopStruck { .. });
const ENDED: fn(&FlightEvent) -> bool = |e| matches!(e, FlightEvent::SwoopEnded { .. });

#[test]
fn a_swoop_strikes_carries_on_and_climbs_back() {
    let volume = bake(&floor(60.0, 20.0), 12.0);
    for dt in [1.0 / 30.0, 1.0 / 60.0, 1.0 / 144.0] {
        let mut sky = Sky::with(&volume, &[wp(10.0, 7.0, 10.0)]);
        let id = sky.ids[0];
        // A player's middle, near the floor.
        let at = wp(20.0, 0.9, 10.0);
        assert!(sky.crowd.swoop(id, dive_at(at)));
        assert!(!sky.crowd.swoop(id, dive_at(at)), "one at a time");
        let home = wp(40.0, 5.0, 10.0);
        sky.target(0, FlightTarget::Point(home));
        let (mut low, mut back) = (f64::MAX, 0.0f64);
        for _ in 0..(12.0 / dt) as usize {
            sky.step(dt);
            low = low.min(sky.at(0).0.y);
            if sky.state(0) == FlyerState::PullingOut {
                back = back.max(sky.at(0).0.y);
            }
        }
        assert!(low < 2.0, "it came down: {low}");
        assert!((back - 7.0).abs() < 0.4, "it climbed back: {back}");
        assert_eq!((sky.count(STRUCK), sky.count(ENDED)), (1, 1), "dt {dt}");
        assert!(sky.at(0).distance(home) < 1.0, "then went to its target");
        assert_eq!(sky.state(0), FlyerState::Arrived);
    }
}

#[test]
fn a_swoop_too_fast_for_its_ticks_still_strikes() {
    let volume = bake(&floor(120.0, 20.0), 12.0);
    let mut sky = Sky::new(&volume, FlightConfig::default());
    let id = sky.add(
        wp(10.0, 8.0, 10.0),
        FlyerParams {
            max_accel_mps2: 400.0,
            ..FlyerParams::default()
        },
    );
    // Two metres a tick, past something it must come within 20 cm of.
    let swoop = Swoop {
        at: wp(70.0, 6.0, 10.0),
        speed_mps: 60.0,
        strike_m: 0.2,
    };
    assert!(sky.crowd.swoop(id, swoop));
    for _ in 0..60 {
        sky.step(1.0 / 30.0);
    }
    assert_eq!((sky.count(STRUCK), sky.count(ENDED)), (1, 1));
}

#[test]
fn swoops_are_refused_blocked_missed_aimed_and_called_off() {
    let mut input = floor(60.0, 20.0);
    input
        .geometry
        .add_box(v(30.0, 0.0, 0.0), v(31.0, 10.0, 20.0));
    let volume = bake(&input, 8.0);
    let start = wp(10.0, 6.0, 10.0);
    // Behind the wall, or not a number: refused, and nothing happens.
    let mut sky = Sky::with(&volume, &[start]);
    let id = sky.ids[0];
    assert!(!sky.crowd.swoop(id, dive_at(wp(40.0, 1.0, 10.0))));
    assert!(!sky.crowd.swoop(id, dive_at(wp(f64::NAN, 1.0, 10.0))));
    sky.step(DT);
    assert_eq!((sky.state(0), sky.events.len()), (FlyerState::Idle, 0));

    // The target slips behind the wall: the wall ends the dive, with no strike.
    assert!(sky.crowd.swoop(id, dive_at(wp(27.0, 3.0, 10.0))));
    sky.run(0.3);
    assert!(sky.crowd.aim_swoop(id, wp(40.0, 3.0, 10.0)));
    sky.run(6.0);
    assert_eq!(
        (sky.count(STRUCK), sky.count(ENDED)),
        (0, 1),
        "{:?}",
        sky.events
    );
    assert!(sky.events.contains(&FlightEvent::SwoopEnded {
        flyer: id,
        struck: false
    }));

    // Aimed at a runner: struck where they are, not where they were.
    let mut sky = Sky::with(&volume, &[start]);
    let mut runner = wp(20.0, 1.0, 4.0);
    assert!(sky.crowd.swoop(id, dive_at(runner)));
    for _ in 0..240 {
        runner = runner.offset(v(0.0, 0.0, 3.0 * DT));
        sky.crowd.aim_swoop(id, runner);
        sky.step(DT);
    }
    assert_eq!(sky.count(STRUCK), 1);

    // One that jumps aside at the last moment is missed.
    let mut sky = Sky::with(&volume, &[start]);
    let at = wp(24.0, 1.0, 10.0);
    assert!(sky.crowd.swoop(id, dive_at(at)));
    for _ in 0..240 {
        if sky.at(0).distance(at) < 1.6 {
            sky.crowd.aim_swoop(id, at.offset(v(0.0, 0.0, 3.0)));
        }
        sky.step(DT);
    }
    assert_eq!(
        (sky.count(STRUCK), sky.count(ENDED)),
        (0, 1),
        "{:?}",
        sky.events
    );
    assert!(!sky.crowd.aim_swoop(id, at), "over");

    // Called off, by itself and by a teleport: ended, once, and straight back to its target.
    for teleport in [false, true] {
        let mut sky = Sky::with(&volume, &[start]);
        sky.target(0, FlightTarget::Point(wp(5.0, 6.0, 5.0)));
        assert!(sky.crowd.swoop(id, dive_at(at)));
        sky.run(0.4);
        if teleport {
            sky.crowd.teleport(id, start).unwrap();
        } else {
            assert!(sky.crowd.cancel_swoop(id));
        }
        assert!(!sky.crowd.cancel_swoop(id));
        sky.run(6.0);
        assert_eq!((sky.count(STRUCK), sky.count(ENDED)), (0, 1));
        assert_eq!(sky.state(0), FlyerState::Arrived);
    }
}

#[test]
fn others_make_way_for_a_diver() {
    let volume = bake(&floor(40.0, 20.0), 12.0);
    let at = wp(24.0, 2.0, 10.0);
    // Two hovering right on its line.
    let mut sky = Sky::with(
        &volume,
        &[wp(8.0, 8.0, 10.0), wp(14.0, 5.8, 10.1), wp(18.0, 4.2, 9.9)],
    );
    assert!(sky.crowd.swoop(sky.ids[0], dive_at(at)));
    let mut closest = f64::MAX;
    while sky.count(ENDED) == 0 {
        sky.step(DT);
        for i in 1..3 {
            closest = closest.min(sky.at(0).distance(sky.at(i)));
        }
    }
    assert_eq!(sky.count(STRUCK), 1);
    assert!(closest > 0.6, "{closest}");
}

#[test]
fn stopped_flyers_hold_and_the_rest_go_round() {
    let volume = bake(&floor(40.0, 20.0), 12.0);
    let mut sky = Sky::with(
        &volume,
        &[wp(20.0, 5.0, 10.0), wp(6.0, 5.0, 10.0), wp(34.0, 5.0, 10.0)],
    );
    sky.target(0, FlightTarget::Stop);
    // These two are head on to each other, with the stopped one half way.
    sky.target(1, FlightTarget::Point(wp(34.0, 5.0, 10.0)));
    sky.target(2, FlightTarget::Point(wp(6.0, 5.0, 10.0)));
    let mut closest = f64::MAX;
    for _ in 0..600 {
        sky.step(DT);
        for (a, b) in [(0, 1), (0, 2), (1, 2)] {
            closest = closest.min(sky.at(a).distance(sky.at(b)));
        }
    }
    assert!(sky.at(0).distance(wp(20.0, 5.0, 10.0)) < 1e-3, "it held");
    assert!(closest > 0.74, "{closest}");
    assert_eq!(sky.arrivals(), 2);
}

/// Two hundred flyers after one goal that never stops, spread round it, through the town.
fn chase(jobs: Option<&JobSystem>, ticks: usize) -> (Vec<WorldPos>, Vec<FlightEvent>, usize) {
    let volume = bake(&town(2), 0.0);
    let mut sky = Sky::new(&volume, FlightConfig::default());
    for p in spots(&volume, 9, 200, 12.0) {
        sky.add(p, FlyerParams::default());
    }
    let mut overlaps: BTreeMap<(usize, usize), u32> = BTreeMap::new();
    let mut lasting = 0;
    for tick in 0..ticks {
        let t = tick as f32 * DT;
        // Along the lanes between the blocks, never slower than a run.
        let goal = wp(f64::from(2.0 + t * 4.0), 0.0, 17.0);
        for i in 0..sky.ids.len() {
            let ring = (i % 25) as f32 * 0.6;
            let point = goal.offset(v(ring - 7.0, 0.0, (i / 25 % 2) as f32 - 0.5));
            let height_m = 2.0 + (i / 25) as f32 * 1.5;
            sky.target(i, FlightTarget::Above { point, height_m });
        }
        sky.crowd.update_with(DT, jobs);
        sky.events.extend(sky.crowd.drain_events());
        let at: Vec<WorldPos> = (0..sky.ids.len()).map(|i| sky.at(i)).collect();
        for a in 0..at.len() {
            assert!(volume.is_open(at[a]));
            for b in a + 1..at.len() {
                if at[a].distance(at[b]) < 0.72 {
                    let n = overlaps.entry((a, b)).or_default();
                    *n += 1;
                    lasting += usize::from(*n == 31);
                } else {
                    overlaps.remove(&(a, b));
                }
            }
        }
    }
    let at = (0..sky.ids.len()).map(|i| sky.at(i)).collect();
    (at, sky.events, lasting)
}

#[test]
fn a_flock_chases_without_solids_or_lasting_overlap_the_same_on_jobs() {
    let ticks = 720;
    let alone = chase(None, ticks);
    assert_eq!(alone.2, 0, "pairs that stayed in each other");
    let goal_x = 2.0 + ticks as f64 / 60.0 * 4.0;
    let near = alone
        .0
        .iter()
        .filter(|p| p.distance(wp(goal_x, 6.0, 17.0)) < 20.0)
        .count();
    assert!(near > 150, "{near} of 200 kept up");
    let alone = chase(None, 200);
    let jobs = JobSystem::new(4);
    assert!(chase(Some(&jobs), 200) == alone, "4 workers");
    let shuffled = JobSystem::with_mode(4, JobMode::Shuffle { seed: 7 });
    assert!(chase(Some(&shuffled), 200) == alone, "shuffled");
}

#[test]
fn a_goal_that_never_stops_starves_nobody() {
    let volume = bake(&town(1), 0.0);
    let config = FlightConfig {
        nodes_per_tick: 256,
        nodes_per_search: 4096,
        ..FlightConfig::default()
    };
    let mut sky = Sky::new(&volume, config);
    // All on the far side of the wall from the goal, so each needs a way through the window.
    let spots = spots(&volume, 5, 300, 12.0);
    for p in spots.iter().filter(|p| p.0.z < 32.0).take(60) {
        sky.add(*p, FlyerParams::default());
    }
    let n = sky.ids.len();
    assert_eq!(n, 60);
    // Each search takes at most its cap and the cost of starting, one after another.
    let bound = (n * (4096 + 16)).div_ceil(256) + 2;
    let mut served = vec![None; n];
    let mut most = 0;
    for tick in 0..bound {
        let goal = wp(20.0 + (tick % 200) as f64 * 0.1, 3.0, 47.0);
        for i in 0..n {
            sky.target(i, FlightTarget::Point(goal));
        }
        sky.step(DT);
        most = most.max(sky.crowd.stats().nodes);
        for (i, served) in served.iter_mut().enumerate() {
            let f = sky.crowd.agent(sky.ids[i]).unwrap();
            if served.is_none() && f.state() == FlyerState::Flying {
                *served = Some(tick);
            }
        }
    }
    let last = served.iter().map(|s| s.unwrap_or(usize::MAX)).max();
    println!("last served at tick {last:?} of {bound}; most nodes in a tick {most}");
    assert!(last < Some(bound));
    assert!(most <= 256 + 16, "{most}");
}

#[test]
fn a_search_past_its_cap_still_gets_there_in_parts() {
    let volume = bake(&town(1), 0.0);
    let config = FlightConfig {
        nodes_per_search: 60,
        ..FlightConfig::default()
    };
    let mut sky = Sky::new(&volume, config);
    sky.add(wp(2.0, 2.0, 2.0), FlyerParams::default());
    sky.target(0, FlightTarget::Point(wp(62.0, 2.0, 30.0)));
    sky.run(40.0);
    assert!(sky.count(|e| matches!(e, FlightEvent::PathReady { partial: true, .. })) > 0);
    assert_eq!(sky.state(0), FlyerState::Arrived, "{:?}", sky.at(0));
}

#[test]
fn a_changed_volume_moves_flyers_out_of_walls_and_plans_again() {
    let mut input = floor(40.0, 12.0);
    input
        .geometry
        .add_box(v(20.0, 0.0, 0.0), v(20.4, 12.0, 4.0));
    input
        .geometry
        .add_box(v(20.0, 0.0, 7.0), v(20.4, 12.0, 12.0));
    let open = bake(&input, 0.0);
    input
        .geometry
        .add_box(v(20.0, 0.0, 4.0), v(20.4, 12.0, 7.0));
    let shut = bake(&input, 0.0);
    let mut sky = Sky::with(&shut, &[wp(6.0, 3.0, 2.0)]);
    sky.target(0, FlightTarget::Point(wp(34.0, 3.0, 2.0)));
    sky.run(1.0);
    assert_eq!(sky.state(0), FlyerState::Failed(FlightFailure::Unreachable));
    sky.crowd.set_volume(open.clone()).unwrap();
    sky.run(12.0);
    assert_eq!(sky.state(0), FlyerState::Arrived);
    // Shut the gap on one that is in it.
    sky.crowd.teleport(sky.ids[0], wp(20.2, 3.0, 5.5)).unwrap();
    sky.crowd.set_volume(shut).unwrap();
    sky.run(8.0);
    assert!(matches!(
        sky.state(0),
        FlyerState::Arrived | FlyerState::Failed(FlightFailure::Unreachable)
    ));
    assert!((sky.at(0).0.x - 20.2).abs() > 0.5);
}

#[test]
#[ignore = "a benchmark"]
fn bench_flight() {
    let _alone = euc_verify_harness::bench::exclusive();
    // Nine towns in a square, 192 m across.
    let mut input = NavInput::default();
    for i in 0..9 {
        let shift = v((i % 3) as f32 * 64.0, 0.0, (i / 3) as f32 * 64.0);
        let g = town(i).geometry;
        for t in &g.triangles {
            let [a, b, c] = t.map(|k| g.vertices[k as usize] + shift);
            input.geometry.add_triangle(a, b, c, AreaId::WALKABLE);
        }
    }
    let mut volume = None;
    let median = |name: &str, mut samples: Vec<f64>| {
        samples.sort_by(f64::total_cmp);
        println!(
            "{name}: median {:.3} ms, worst {:.3} ms",
            samples[samples.len() / 2],
            samples[samples.len() - 1]
        );
    };
    median(
        "flight bake 192 m",
        euc_verify_harness::bench::measure("flight bake", || volume = Some(bake(&input, 0.0))),
    );
    let volume = volume.unwrap();
    println!(
        "{} open cubes, {:.1} MB",
        volume.open_cubes(),
        volume.memory_bytes() as f64 / 1e6
    );
    for (name, jobs) in [("inline", None), ("3 workers", Some(JobSystem::new(3)))] {
        let mut sky = Sky::new(&volume, FlightConfig::default());
        for p in spots(&volume, 9, 500, 12.0) {
            sky.add(p, FlyerParams::default());
        }
        let mut tick = 0;
        let mut step = || {
            let t = tick as f32 * DT;
            tick += 1;
            let goal = wp(f64::from(2.0 + (t * 4.0) % 180.0), 0.0, 17.5);
            for i in 0..sky.ids.len() {
                let point = goal.offset(v((i % 25) as f32 * 0.6 - 7.0, 0.0, 0.0));
                let height_m = 2.0 + (i / 25) as f32 * 1.2;
                sky.target(i, FlightTarget::Above { point, height_m });
            }
            sky.crowd.update_with(DT, jobs.as_ref());
            sky.crowd.drain_events().for_each(drop);
        };
        for _ in 0..30 {
            step();
        }
        let samples = euc_verify_harness::bench::measure("flight step", &mut step);
        median(&format!("500 flyers, {name}"), samples);
        println!("{:?}", sky.crowd.stats());
    }
}
