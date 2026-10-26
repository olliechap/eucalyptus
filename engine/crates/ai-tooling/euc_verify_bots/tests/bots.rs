//! Bots and detectors on the fixture maps (VER-03).

use euc_verify_bots::fixture::{FixtureMap, TICK_HZ};
use euc_verify_bots::{
    BotObservation, BotRun, BotScript, BotSettings, BotSetup, BotWorld, Detector,
    DetectorObservation, ExplorerBot, FallThroughDetector, FindingKind, InputFrame,
    OutOfBoundsDetector, ScriptedBot, SnapshotId, StuckDetector, Waypoint,
};

/// A loop with a patch of glue on its lower corridor.
const GLUE_LOOP: &str = "
    ##########
    #S.......#
    #.######.#
    #...G....#
    ##########
";

/// A route along the top, down the right and back along the bottom.
fn lap() -> BotScript {
    let stop = |x: f64, z: f64| Waypoint {
        at: [x, 0.0, z],
        radius: 0.3,
        wait_ticks: 0,
    };
    BotScript {
        name: "lap".into(),
        waypoints: vec![stop(8.5, 1.5), stop(8.5, 3.5), stop(1.5, 3.5)],
        looped: false,
    }
}

fn detectors(settings: BotSettings) -> impl Fn() -> Vec<Box<dyn Detector>> {
    move || {
        vec![
            Box::new(StuckDetector::new(&settings, TICK_HZ)) as Box<dyn Detector>,
            Box::new(FallThroughDetector::new(&settings)),
            Box::new(OutOfBoundsDetector::new(&settings, TICK_HZ)),
        ]
    }
}

#[test]
fn stuck_detector_fires_on_fixture_map() {
    let settings = BotSettings::default();
    // The route reaches the glue in about 3 s; the detector needs 30 s of it.
    let ticks = 40 * u64::from(TICK_HZ);
    let mut run = BotRun::new(FixtureMap::parse(GLUE_LOOP), 1, detectors(settings))
        .with_bot(0, Box::new(ScriptedBot::new(lap())));
    let report = run.run(ticks, &settings).unwrap();
    assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
    let stuck = &report.findings[0];
    assert_eq!(stuck.kind, FindingKind::Stuck);
    let [x, _, z] = stuck.world_pos.unwrap();
    assert!(
        (4.0..5.0).contains(&x) && (3.0..4.0).contains(&z),
        "{x} {z}"
    );
    assert_eq!(stuck.identity, ["stuck", "4,0,3"]);

    // The same lap without the glue finishes and finds nothing.
    let clean = GLUE_LOOP.replace('G', ".");
    let mut run = BotRun::new(FixtureMap::parse(&clean), 1, detectors(settings))
        .with_bot(0, Box::new(ScriptedBot::new(lap())));
    let report = run.run(ticks, &settings).unwrap();
    assert!(report.findings.is_empty(), "{:?}", report.findings);
    let end = run.world().position(0).unwrap();
    assert!(
        (end[0] - 1.5).abs() < 0.3 && (end[2] - 3.5).abs() < 0.3,
        "{end:?}"
    );
}

/// Rooms joined by doorways and a dead-end corridor.
const ROOMS: &str = "
    ######################
    #S.....#......#......#
    #......#......#......#
    #.............#......#
    #......#......#......#
    ####.######.#####.####
    #......#.............#
    #......#......#......#
    #.............#......#
    #......#......#......#
    ########.#############
    #....................#
    ######################
";

fn explore(seed: u64, ticks: u64) -> (f64, u32) {
    let settings = BotSettings::default();
    let mut run = BotRun::new(FixtureMap::parse(ROOMS), seed, detectors(settings))
        .with_bot(0, Box::new(ExplorerBot::new()));
    let report = run.run(ticks, &settings).unwrap();
    assert!(report.findings.is_empty(), "{:?}", report.findings);
    (report.coverage[0].2.unwrap(), report.restores)
}

#[test]
fn explorer_reaches_coverage_target_on_fixture() {
    let target = BotSettings::default().explorer_coverage_target;
    // Five minutes of play.
    let ticks = 300 * u64::from(TICK_HZ);
    for seed in 1..=4 {
        let (coverage, restores) = explore(seed, ticks);
        assert!(coverage >= target, "seed {seed}: {coverage} under {target}");
        assert!(restores > 10, "it went back to the frontier: {restores}");
        // The same seed explores the same way.
        assert_eq!(explore(seed, ticks), (coverage, restores));
    }
}

#[test]
fn explorer_lingers_on_a_stuck_spot_until_it_is_found() {
    let settings = BotSettings::default();
    let explorer = ExplorerBot::new().with_linger_s(settings.stuck_s + 1.0);
    let mut run = BotRun::new(FixtureMap::parse(GLUE_LOOP), 2, detectors(settings))
        .with_bot(0, Box::new(explorer));
    let report = run.run(180 * u64::from(TICK_HZ), &settings).unwrap();
    assert!(
        !report.findings.is_empty(),
        "the explorer never stayed on the glue"
    );
    for finding in &report.findings {
        assert_eq!(finding.kind, FindingKind::Stuck);
        assert_eq!(finding.identity, ["stuck", "4,0,3"]);
    }
}

#[test]
fn coverage_under_the_floor_is_a_finding() {
    let settings = BotSettings::default();
    let mut run = BotRun::new(FixtureMap::parse(ROOMS), 3, detectors(settings))
        .with_bot(0, Box::new(ExplorerBot::new()));
    let report = run.run(30, &settings).unwrap();
    let findings = report.coverage_findings(&settings, "rooms");
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].kind, FindingKind::ScenarioAssertion);
}

#[test]
fn a_hole_in_the_floor_is_a_fall_through() {
    let settings = BotSettings::default();
    let map = "
        #######
        #S..H.#
        #######
    ";
    let script = BotScript {
        name: "into the hole".into(),
        waypoints: vec![Waypoint {
            at: [5.5, 0.0, 1.5],
            radius: 0.2,
            wait_ticks: 0,
        }],
        looped: false,
    };
    let mut run = BotRun::new(FixtureMap::parse(map), 1, detectors(settings))
        .with_bot(0, Box::new(ScriptedBot::new(script)));
    let report = run.run(10 * u64::from(TICK_HZ), &settings).unwrap();
    let kinds: Vec<FindingKind> = report.findings.iter().map(|f| f.kind).collect();
    assert_eq!(kinds, [FindingKind::FallThrough]);
}

/// A world that checks every call a run makes: frames only, for the tick being stepped, in the
/// setup's shape; nothing moves between steps but a restore.
struct Checked {
    inner: FixtureMap,
    last: Vec<Option<[f64; 3]>>,
    frames: u64,
}

impl Checked {
    fn positions(&self) -> Vec<Option<[f64; 3]>> {
        self.inner
            .players()
            .into_iter()
            .map(|p| self.inner.position(p))
            .collect()
    }
}

impl BotWorld for Checked {
    fn setup(&self) -> BotSetup {
        self.inner.setup()
    }
    fn players(&self) -> Vec<u8> {
        self.inner.players()
    }
    fn tick(&self) -> u64 {
        self.inner.tick()
    }
    fn observe(&self, player: u8) -> BotObservation {
        self.inner.observe(player)
    }
    fn detector_view(&self, player: u8) -> DetectorObservation {
        self.inner.detector_view(player)
    }
    fn step(&mut self, inputs: &[(u8, InputFrame)]) -> Result<(), String> {
        assert_eq!(
            self.positions(),
            self.last,
            "the world moved outside a step"
        );
        for (_, frame) in inputs {
            assert_eq!(frame.tick, self.inner.tick());
            assert_eq!(frame.axes.len(), self.inner.setup().axes);
            assert!(frame.axes.iter().all(|a| (-1.0..=1.0).contains(a)));
            assert_eq!((frame.buttons, frame.edges.len()), (0, 0));
            self.frames += 1;
        }
        self.inner.step(inputs)?;
        self.last = self.positions();
        Ok(())
    }
    fn snapshot(&mut self) -> Option<SnapshotId> {
        self.inner.snapshot()
    }
    fn restore(&mut self, id: SnapshotId) -> bool {
        let restored = self.inner.restore(id);
        self.last = self.positions();
        restored
    }
}

#[test]
fn bots_only_emit_input_frames() {
    let settings = BotSettings::default();
    let two = ROOMS.replacen("#......#......#......#", "#......#..S...#......#", 1);
    let inner = FixtureMap::parse(&two);
    let world = Checked {
        last: inner
            .players()
            .into_iter()
            .map(|p| inner.position(p))
            .collect(),
        inner,
        frames: 0,
    };
    let mut run = BotRun::new(world, 5, detectors(settings))
        .with_bot(0, Box::new(ScriptedBot::new(lap())))
        .with_bot(1, Box::new(ExplorerBot::new()));
    let ticks = 20 * u64::from(TICK_HZ);
    let report = run.run(ticks, &settings).unwrap();
    assert_eq!(report.ticks, ticks);
    assert_eq!(run.world().frames, 2 * ticks, "one frame per bot per tick");
    assert_eq!(run.world().inner.steps, ticks);
    assert!(report.restores > 0 && report.snapshots > 0);
}
