//! VER-06: the streaming gates on a generated world.

use euc_verify_bots::streaming::{
    cases, circuit, drive_300, fly_500, generate, run_case, teleport_random, StreamCase,
    StreamLimits, StreamReport, StreamRoute, StreamWorld, DRIVE_300_MPS, STREAM_TICK_HZ,
};
use euc_world::{PartitionRole, PartitionSettings};

fn slice() -> u32 {
    PartitionSettings::defaults(PartitionRole::Client)
        .stream
        .activate_slice_entities
}

fn run(case: &StreamCase) -> StreamReport {
    let report = run_case(case).unwrap();
    eprintln!("{report:?}");
    report
}

/// `case` cut to `seconds` of counted time: the full lengths are the ignored test below.
fn short(mut case: StreamCase, seconds: u32) -> StreamCase {
    case.max_ticks = STREAM_TICK_HZ * seconds;
    case
}

#[test]
fn drive_300_meets_the_target() {
    let report = run(&short(drive_300(), 90));
    assert_eq!(report.ticks, STREAM_TICK_HZ * 90);
    assert_eq!(
        report.check(&StreamLimits::target(slice())),
        Vec::<String>::new()
    );
    // It really drove: 7.5 km of cells came and went, on time.
    assert!(report.cells_activated > 500, "{}", report.cells_activated);
    assert!(report.deadlines_met > 400, "{}", report.deadlines_met);
    assert!(report.origin_shifts >= 2);
    assert_eq!(report.pop_in_events, 0);
}

#[test]
fn fly_500_has_no_hole() {
    let report = run(&short(fly_500(), 60));
    assert_eq!(report.ticks, STREAM_TICK_HZ * 60);
    assert_eq!(report.hole_cell_ticks, 0);
    assert_eq!(
        report.check(&StreamLimits::target(slice())),
        Vec::<String>::new()
    );
    assert!(report.cells_activated > 800, "{}", report.cells_activated);
}

#[test]
fn teleports_are_ready_within_the_fade() {
    let mut case = teleport_random();
    case.route = StreamRoute::Teleports {
        count: 8,
        seed: 0x7E1E,
        dwell_ticks: STREAM_TICK_HZ / 2,
    };
    let report = run(&case);
    assert_eq!(report.teleports_unready, 0);
    assert!(report.max_teleport_wait_ticks > 6);
    assert_eq!(
        report.check(&StreamLimits::target(slice())),
        Vec::<String>::new()
    );
    // Arriving at a region that is ready is not a pop-in.
    assert_eq!(report.pop_in_events, 0);
}

#[test]
fn laps_of_a_circuit_do_not_grow() {
    let report = run(&circuit());
    assert_eq!(report.lap_live_entities.len(), 4);
    assert_eq!(
        report.check(&StreamLimits::target(slice())),
        Vec::<String>::new()
    );
    let first = report.lap_live_entities[0];
    assert!(first > 0);
    assert!(
        report.lap_live_entities.iter().all(|n| *n == first),
        "{report:?}"
    );
    assert!(report
        .lap_resident_cells
        .iter()
        .all(|n| *n == report.lap_resident_cells[0]));
    assert_eq!((report.leaked_entities, report.leaked_cells), (0, 0));
}

/// The spec's lengths: ten minutes on the ground, five in the air, twenty teleports. Minutes
/// of wall time in a debug build, so they run when asked for:
/// `cargo test -p euc_verify_bots --release --test streaming -- --ignored`.
#[test]
#[ignore = "full-length streaming gates: run with --release -- --ignored"]
fn the_full_length_cases_meet_the_target() {
    for case in [drive_300(), fly_500(), teleport_random()] {
        let report = run(&case);
        assert_eq!(
            report.check(&StreamLimits::target(slice())),
            Vec::<String>::new()
        );
    }
}

#[test]
fn the_gates_fail_when_streaming_is_made_worse() {
    // No look-ahead on a slow disk: cells arrive after the car does.
    let mut slow = drive_300();
    slow.name = "drive_300_blind".to_string();
    slow.lookahead_s = Some(0.0);
    slow.world.read_latency_ticks = 40;
    slow.max_ticks = STREAM_TICK_HZ * 30;
    let report = run(&slow);
    assert!(report.pop_in_events > 20, "{}", report.pop_in_events);
    let broken = report.check(&StreamLimits::hard(slice()));
    assert_eq!(broken.len(), 1, "{broken:?}");
    assert!(broken[0].starts_with("drive_300_blind: "), "{broken:?}");
    assert!(
        broken[0].contains("pop-ins per 10 min, limit 3"),
        "{broken:?}"
    );
    // No proxies: an aircraft outruns the content and sees holes.
    let mut bare = fly_500();
    bare.world.hlod_top_level = 0;
    bare.world.read_latency_ticks = 40;
    bare.lookahead_s = Some(0.0);
    bare.max_ticks = STREAM_TICK_HZ * 30;
    let report = run(&bare);
    assert!(report.hole_cell_ticks > 0);
    assert!(report
        .check(&StreamLimits::hard(slice()))
        .iter()
        .any(|line| line.contains("cell-ticks with a hole")));
    // A disk too slow for the fade.
    let mut stuck = teleport_random();
    stuck.world.read_latency_ticks = 240;
    stuck.route = StreamRoute::Teleports {
        count: 2,
        seed: 1,
        dwell_ticks: 0,
    };
    stuck.max_ticks = STREAM_TICK_HZ * 30;
    let report = run(&stuck);
    assert!(report
        .check(&StreamLimits::hard(slice()))
        .iter()
        .any(|line| line.contains("a teleport waited") || line.contains("never became ready")));
    // The limits themselves.
    let target = StreamLimits::target(100);
    let hard = StreamLimits::hard(100);
    assert_eq!(
        (target.max_pop_ins_per_10_min, hard.max_pop_ins_per_10_min),
        (0.0, 3.0)
    );
    assert_eq!(
        (target.max_teleport_wait_ticks, hard.max_teleport_wait_ticks),
        (90, 180)
    );
    assert_eq!(
        (target.max_hole_cell_ticks, hard.max_hole_cell_ticks),
        (0, 0)
    );
}

#[test]
fn a_case_runs_the_same_twice_and_round_trips_through_ron() {
    let mut case = drive_300();
    case.max_ticks = STREAM_TICK_HZ * 10;
    let first = run_case(&case).unwrap();
    assert_eq!(run_case(&case).unwrap(), first);
    assert_ne!(first.timeline_hash, 0);
    // Another disk seed is another run.
    let mut other = case.clone();
    other.world.seed += 1;
    assert_ne!(run_case(&other).unwrap().timeline_hash, first.timeline_hash);
    for case in cases().values() {
        let text = ron::to_string(case).unwrap();
        assert_eq!(&ron::from_str::<StreamCase>(&text).unwrap(), case);
    }
    assert_eq!(
        cases().keys().copied().collect::<Vec<_>>(),
        ["circuit", "drive_300", "fly_500", "teleport_random"]
    );
    let StreamRoute::Path { speed_mps, .. } = drive_300().route else {
        panic!("drive_300 is a path");
    };
    assert_eq!(speed_mps, DRIVE_300_MPS);
}

#[test]
fn a_case_that_cannot_be_built_says_why() {
    let mut world = StreamWorld::city();
    world.half_cells = 0;
    assert!(generate(&world).unwrap_err().contains("half_cells"));
    world = StreamWorld::city();
    world.hlod_top_level = 8;
    assert!(generate(&world).unwrap_err().contains("hlod_top_level"));
    let mut case = drive_300();
    case.route = StreamRoute::Path {
        points: vec![[0.0, 0.0, 0.0]],
        speed_mps: 10.0,
        air: false,
        laps: 1,
    };
    assert!(run_case(&case).unwrap_err().contains("two points"));
    case.route = StreamRoute::Path {
        points: vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
        speed_mps: 0.0,
        air: false,
        laps: 1,
    };
    assert!(run_case(&case).unwrap_err().contains("speed"));
}
