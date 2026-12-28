//! VER-06: the streaming gates on a generated world, and WPART-39's `interior_hop`.

use euc_verify_bots::streaming::{
    cases, circuit, drive_300, fly_500, generate, interior_hop, run_case, run_case_metered,
    run_case_timed, teleport_random, StreamCase, StreamLimits, StreamReport, StreamRoute,
    StreamTiming, StreamWorld, DRIVE_300_MPS, STREAM_TICK_HZ,
};
use euc_world::{PartitionRole, PartitionSettings, PortalGraph, PortalKind, PORTAL_STARTS_OPEN};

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
    // Arriving at a region that is ready is not a pop-in, and finds its proxies there
    // (WPART-49).
    assert_eq!(report.pop_in_events, 0);
    assert_eq!((report.late_proxy_ticks, report.late_proxy_events), (0, 0));
    // The resident payload row, for the proxies of two places at once (WPART-50): each holds its
    // 2 KiB mesh here, and at the 1 MB a 512 atlas adds they stay inside the row too.
    assert!(report.peak_resident_proxies > 500, "{report:?}");
    assert_eq!(
        report.peak_proxy_resident_bytes,
        u64::from(report.peak_resident_proxies) * 2_048
    );
    assert!(report.peak_proxy_in_flight_bytes > 0);
    let with_atlases = StreamReport {
        peak_proxy_resident_bytes: u64::from(report.peak_resident_proxies) * 1_100_000,
        ..report.clone()
    };
    let limits = StreamLimits::target(slice());
    assert_eq!(with_atlases.check(&limits), Vec::<String>::new());
    // Every content cell came with the pin, before the source: none was needed at a time, and
    // the cells that only carry proxies ask for nothing (WPART-48).
    assert_eq!((report.deadlines_met, report.deadlines_missed), (0, 0));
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

/// `interior_hop` with only the first `doors` street doors.
fn hop(doors: u32) -> StreamCase {
    let mut case = interior_hop();
    case.route = StreamRoute::InteriorHop {
        doors,
        speed_mps: 5.0,
        open_within_m: 2.0,
    };
    case
}

#[test]
fn interior_hop_meets_the_target() {
    let report = run(&hop(16));
    assert_eq!(
        report.check(&StreamLimits::target(slice())),
        Vec::<String>::new()
    );
    // Sixteen buildings: 14 street doors, two openings, and 8 inner doors.
    assert_eq!(report.doors_passed, 22);
    assert!(report.ticks < interior_hop().max_ticks, "the walk ended");
    assert_eq!(
        (report.interior_pop_in_events, report.interior_pop_in_ticks),
        (0, 0)
    );
    assert_eq!(report.interior_hole_ticks, 0);
    assert_eq!(
        (
            report.interiors_leaked,
            report.leaked_entities,
            report.leaked_cells
        ),
        (0, 0, 0)
    );
    // Time-to-need: the budget row's target for the rooms (WPART-47), each a want of its own.
    assert!(report.interior_deadline_hit_ratio() >= 0.995, "{report:?}");
    assert!(report.interior_deadlines_met >= 24, "{report:?}");
    // And for the cells of the walk, which come one look-ahead sample ahead (WPART-48).
    assert!(report.cell_deadlines().0 >= 15, "{report:?}");
    // Rooms really came up: some were live together, each 600 entities and its instance.
    assert!(report.peak_live_entities > 3 * 601, "{report:?}");
}

#[test]
fn the_interior_city_is_the_street_the_case_names() {
    let (manifest, _) = generate(&StreamWorld::interior_city()).unwrap();
    assert_eq!(
        (manifest.interiors().count(), manifest.portals().count()),
        (96, 96)
    );
    let street: Vec<_> = manifest.portals().filter(|p| p.to.is_none()).collect();
    assert_eq!(street.len(), 64);
    let open = |p: &&euc_world::PortalRecord| p.flags & PORTAL_STARTS_OPEN != 0;
    assert_eq!(street.iter().filter(open).count(), 16);
    assert_eq!(
        street
            .iter()
            .filter(|p| p.kind == PortalKind::Opening)
            .count(),
        8
    );
    // Every inner door is closed, between a front room and its back room.
    let inner: Vec<_> = manifest.portals().filter(|p| p.to.is_some()).collect();
    assert_eq!(inner.len(), 32);
    assert!(inner
        .iter()
        .all(|p| p.kind == PortalKind::Door && p.flags == 0));
    let graph = PortalGraph::from_manifest(&manifest);
    for room in manifest.interiors() {
        assert_eq!(room.host.level(), 0);
        assert_eq!(graph.interior_at(room.bounds.center()), Some(room.id));
        assert!(room.bounds.min.0.x >= room.host.bounds(manifest.grid()).min.0.x);
        assert!(room.bounds.max.0.x <= room.host.bounds(manifest.grid()).max.0.x);
        // One instance list and the one level every room shares.
        let payloads: Vec<_> = manifest.interior_payloads(&room).collect();
        assert_eq!(payloads.len(), 2);
    }
    // A world without interiors has none: today's cases are what they were.
    let (city, _) = generate(&StreamWorld::city()).unwrap();
    assert_eq!((city.interiors().count(), city.portals().count()), (0, 0));
}

/// The spec's lengths: ten minutes on the ground, five in the air, twenty teleports, the
/// four laps of the circuit, and the 64 buildings of `interior_hop`. Minutes of wall time even optimised, so only the nightly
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
    let mut doors_passed = 0;
    for case in [
        drive_300(),
        fly_500(),
        teleport_random(),
        circuit(),
        interior_hop(),
    ] {
        let (report, timing) = run_case_timed(&case).unwrap();
        eprintln!("{report:?}");
        doors_passed = doors_passed.max(report.doors_passed);
        if report.name == "interior_hop" {
            assert!(report.interior_deadline_hit_ratio() >= 0.995, "{report:?}");
        }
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
    // World partition's v2 row: 50 doors.
    assert!(doors_passed >= 50, "{doors_passed} doors");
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
    assert_eq!(broken.len(), 3, "{broken:?}");
    assert!(broken[0].starts_with("drive_300_blind: "), "{broken:?}");
    // The proxies ahead arrive after it too: the HLOD gap row (WPART-49).
    assert!(report.late_proxy_events > 100, "{report:?}");
    assert!(
        broken[1].contains("proxy-ticks with a proxy in range and not resident")
            && broken[1].ends_with("limit 0"),
        "{broken:?}"
    );
    // And after it needed them: the time-to-need row (WPART-48).
    assert_eq!(report.cell_deadlines().0, 0);
    assert!(
        broken[2].contains("0.00% of cell deadlines met (0 of ") && broken[2].ends_with("98.0%"),
        "{broken:?}"
    );
    // With all its look-ahead, a disk that takes longer than that is late too.
    let mut slow = drive_300();
    slow.name = "drive_300_slow".to_string();
    slow.world.read_latency_ticks = 4 * STREAM_TICK_HZ;
    slow.max_ticks = STREAM_TICK_HZ * 30;
    let report = run(&slow);
    assert!(report.cell_deadline_hit_ratio() < 0.5, "{report:?}");
    assert!(report
        .check(&StreamLimits::hard(slice()))
        .iter()
        .any(|line| line.contains("of cell deadlines met")));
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
    // Rooms asked for 3 m from the door on a slow disk: the door opens on nothing.
    let mut late = hop(4);
    late.name = "interior_hop_late".to_string();
    late.interior_radii_m = Some((3.0, 2.0));
    late.world.read_latency_ticks = 40;
    let report = run(&late);
    assert!(report.interior_pop_in_events > 0, "{report:?}");
    // Each was needed 1 m after it was asked for, so its deadline is missed too.
    assert!(report.interior_deadline_hit_ratio() < 0.98, "{report:?}");
    assert!(report.interior_deadlines_missed > 0, "{report:?}");
    let broken = report.check(&StreamLimits::hard(slice()));
    assert!(
        broken.iter().any(|line| {
            line.starts_with("interior_hop_late: ")
                && line.contains("interior pop-ins per 10 min, limit 3")
        }),
        "{broken:?}"
    );
    assert!(
        broken
            .iter()
            .any(|line| line.contains("with an interior hole, limit 0")),
        "{broken:?}"
    );
    assert!(
        broken
            .iter()
            .any(|line| line.contains("of interior deadlines met")),
        "{broken:?}"
    );
    // Cells and interiors are held to the row apart: many of one do not hide the other's misses.
    let mut hidden = report.clone();
    (hidden.deadlines_met, hidden.deadlines_missed) = (100_002, 2);
    (
        hidden.interior_deadlines_met,
        hidden.interior_deadlines_missed,
    ) = (2, 2);
    let broken = hidden.check(&StreamLimits::hard(slice()));
    assert!(
        broken
            .iter()
            .any(|line| line.contains("50.00% of interior deadlines met (2 of 4)")),
        "{broken:?}"
    );
    assert!(!broken.iter().any(|line| line.contains("of cell deadlines")));
    // A room that never goes is a leak.
    let mut left = report.clone();
    left.interiors_leaked = 1;
    assert!(left
        .check(&StreamLimits::hard(slice()))
        .iter()
        .any(|line| line.contains("1 interiors left after the source was removed")));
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
    assert_eq!(
        (target.min_deadline_hit_ratio, hard.min_deadline_hit_ratio),
        (0.995, 0.98)
    );
    // A proxy in range and not resident has the hole row (WPART-49).
    assert_eq!(
        (target.max_late_proxy_ticks, hard.max_late_proxy_ticks),
        (0, 0)
    );
    // The proxies alone are held to the resident payload row (WPART-50).
    assert_eq!(
        (
            target.max_proxy_resident_bytes,
            hard.max_proxy_resident_bytes
        ),
        (6_000_000_000, 8_000_000_000)
    );
    let mut heavy = run(&short(drive_300(), 1));
    heavy.peak_proxy_resident_bytes = 6_000_000_001;
    assert!(heavy.check(&hard).is_empty());
    let broken = heavy.check(&target);
    assert_eq!(broken.len(), 1, "{broken:?}");
    assert!(broken[0].contains("6000000001 bytes of proxies resident, limit 6000000000"));
    // Interiors have the same two rows (reviews/wpart15-ruling.md D6).
    assert_eq!(
        (
            target.max_interior_pop_ins_per_10_min,
            hard.max_interior_pop_ins_per_10_min
        ),
        (0.0, 3.0)
    );
    assert_eq!(
        (target.max_interior_hole_ticks, hard.max_interior_hole_ticks),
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
    // And with interiors, whose changes are part of the timeline.
    let walk = hop(2);
    let first = run_case(&walk).unwrap();
    assert_eq!(run_case(&walk).unwrap(), first);
    let mut other = walk.clone();
    other.world.seed += 1;
    assert_ne!(run_case(&other).unwrap().timeline_hash, first.timeline_hash);
    for case in cases().values() {
        let text = ron::to_string(case).unwrap();
        assert_eq!(&ron::from_str::<StreamCase>(&text).unwrap(), case);
        // A case without interiors is written as it was before there were any.
        assert_eq!(
            text.contains("interior"),
            case.name == "interior_hop",
            "{text}"
        );
    }
    assert_eq!(
        cases().keys().copied().collect::<Vec<_>>(),
        [
            "circuit",
            "drive_300",
            "fly_500",
            "interior_hop",
            "teleport_random"
        ]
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
    let mut world = StreamWorld::interior_city();
    world.half_cells = 1;
    assert!(generate(&world).unwrap_err().contains("do not fit"));
    assert!(run_case(&hop(0)).unwrap_err().contains("street doors"));
    assert!(run_case(&hop(65)).unwrap_err().contains("street with 64"));
    let mut case = hop(1);
    case.interior_radii_m = Some((10.0, 20.0));
    assert!(run_case(&case).unwrap_err().contains("interior radii"));
    case = hop(1);
    case.route = StreamRoute::InteriorHop {
        doors: 1,
        speed_mps: f64::NAN,
        open_within_m: 2.0,
    };
    assert!(run_case(&case).unwrap_err().contains("speed"));
    case.route = StreamRoute::InteriorHop {
        doors: 1,
        speed_mps: 5.0,
        open_within_m: -1.0,
    };
    assert!(run_case(&case).unwrap_err().contains("opens doors"));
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
