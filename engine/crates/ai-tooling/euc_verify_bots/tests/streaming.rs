//! VER-06: the streaming gates on a generated world.

use euc_verify_bots::streaming::{
    cases, circuit, drive_300, fly_500, generate, run_case, run_case_metered, run_case_timed,
    teleport_random, StreamCase, StreamLimits, StreamReport, StreamRoute, StreamTiming,
    StreamWorld, DRIVE_300_MPS, STREAM_TICK_HZ,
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

/// The spec's lengths: ten minutes on the ground, five in the air, twenty teleports, and the
/// four laps of the circuit. Minutes of wall time even optimised, so only the nightly
/// `gate.streaming_full` (verify/gates/engine.ron, VER-28) runs them:
/// `cargo test -p euc_verify_bots --release --test streaming -- --ignored
/// the_full_length_cases_meet_the_target --exact --nocapture`.
///
/// It prints each case's verdict against world partition's target and hard columns, then the
/// wall time of the partition's update per tick, and fails when a case misses the target,
/// saying whether it is inside the hard limit. The times are logged, never judged; it holds
/// the bench lock so that nothing shares its wall time.
#[test]
#[ignore = "full-length streaming gates: nightly gate.streaming_full, run with --release -- --ignored"]
fn the_full_length_cases_meet_the_target() {
    let _bench = euc_verify_harness::bench::exclusive();
    let mut verdicts = Vec::new();
    let mut timings = Vec::new();
    for case in [drive_300(), fly_500(), teleport_random(), circuit()] {
        let (report, timing) = run_case_timed(&case).unwrap();
        eprintln!("{report:?}");
        verdicts.push(report.judge(slice()));
        timings.push(timing);
    }
    eprintln!("streaming, full length: each case against world partition's budget table");
    for verdict in &verdicts {
        eprintln!("  {}", verdict.line());
        for broken in &verdict.target {
            eprintln!("    target: {broken}");
        }
        for broken in &verdict.hard {
            eprintln!("    hard:   {broken}");
        }
    }
    eprintln!("the partition's update, wall time (logged, not judged):");
    eprintln!("  {}", euc_verify_harness::bench::host_header());
    for timing in &timings {
        eprintln!("  {timing}");
    }
    let missed: Vec<String> = verdicts
        .iter()
        .filter(|v| !v.meets_target())
        .map(|v| {
            let hard = if v.hard.is_empty() {
                "inside the hard limit"
            } else {
                "past the hard limit"
            };
            format!("{} ({hard}): {}", v.name, v.target.join("; "))
        })
        .collect();
    assert!(missed.is_empty(), "missed the target: {missed:#?}");
}

#[test]
fn a_verdict_reports_both_columns() {
    let mut report = run(&short(drive_300(), 2));
    assert_eq!(
        report
            .judge(slice())
            .line()
            .split_whitespace()
            .collect::<Vec<_>>(),
        ["drive_300", "target", "pass", "hard", "pass"]
    );
    // Two pop-ins in two seconds: past both columns.
    report.pop_in_events = 2;
    let verdict = report.judge(slice());
    assert!(!verdict.meets_target());
    assert_eq!((verdict.target.len(), verdict.hard.len()), (1, 1));
    // One pop-in in ten minutes: past the target, inside the hard limit.
    report.ticks = STREAM_TICK_HZ * 600;
    report.pop_in_events = 1;
    let verdict = report.judge(slice());
    assert_eq!((verdict.target.len(), verdict.hard.len()), (1, 0));
    assert!(verdict.line().contains("target FAIL"), "{}", verdict.line());
    assert!(verdict.line().contains("hard pass"), "{}", verdict.line());
}

#[test]
fn a_timed_run_reports_what_an_untimed_one_does() {
    let case = short(circuit(), 3);
    let (report, timing) = run_case_timed(&case).unwrap();
    assert_eq!(report, run_case(&case).unwrap());
    assert_eq!(timing.name, "circuit");
    assert_eq!(timing.ticks(), report.ticks as usize);
    assert_eq!(timing.activating.len(), timing.ticks());
    assert!(timing.cells_examined > 0);
    assert!(timing.quantile_ns(0.5) <= timing.quantile_ns(0.99));
    assert!(timing.quantile_ns(0.99) <= timing.quantile_ns(1.0));
    assert_eq!(
        timing.quantile_ns(1.0),
        *timing.update_ns.iter().max().unwrap()
    );
    let line = timing.to_string();
    assert!(line.starts_with("circuit: 180 ticks"), "{line}");
    assert!(StreamTiming::default().to_string().contains("0 ticks"));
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

/// The instruction count of world partition's update a tick (WPART-32), under `xtask instr`:
/// `cargo run -p xtask -- instr --bench euc_verify_bots:streaming:bench_partition_update`.
/// The short teleport case of `teleports_are_ready_within_the_fade`, whose ticks each run
/// the HLOD runtime over proxies of every level in view; only the route's ticks are counted,
/// not the world's generation or the warm-up.
#[test]
#[ignore = "instruction-count bench: run by xtask instr"]
fn bench_partition_update() {
    let _bench = euc_verify_harness::bench::exclusive();
    let mut case = teleport_random();
    case.route = StreamRoute::Teleports {
        count: 8,
        seed: 0x7E1E,
        dwell_ticks: STREAM_TICK_HZ / 2,
    };
    euc_verify_harness::bench::count_from_here();
    let (report, timing) =
        run_case_metered(&case, |update| euc_verify_harness::bench::counted(update)).unwrap();
    let units = euc_verify_harness::bench::record_counted(
        &format!("{}::bench_partition_update", env!("CARGO_PKG_NAME")),
        "tick",
    );
    eprintln!("{report:?}");
    eprintln!("{timing}");
    assert_eq!(units, u64::from(report.ticks));
}
