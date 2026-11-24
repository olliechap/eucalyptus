//! Bots on engine-mcp headless sessions (VER-11): frames in through `input_inject`, views out
//! through `session_observe`.

use euc_agent_surface::{Grants, Registry};
use euc_engine_mcp::{EcsSurface, InputSurface, SessionSurface, Sessions};
use euc_verify::scenario::{CallRecord, HeadlessSession, McpSession, Stepped};
use euc_verify::VerifyError;
use euc_verify_bots::fixture::FixtureMap;
use euc_verify_bots::{
    BotRun, BotScript, BotSettings, BotSetup, BotWorld, Detector, DetectorObservation, ExplorerBot,
    FindingKind, HitchDetector, InputFrame, ScriptedBot, SessionWorld, SnapshotId,
    SoftLockDetector, StuckDetector, Waypoint, SANDBOX_MOVE, SESSION_TICK_HZ,
};
use serde_json::{json, Value};

fn registry() -> Registry {
    let sessions = Sessions::sandbox();
    let mut registry = Registry::new(Grants::all());
    registry.register(SessionSurface(sessions.clone())).unwrap();
    registry.register(EcsSurface(sessions.clone())).unwrap();
    registry.register(InputSurface::new(sessions)).unwrap();
    registry
}

fn spawn(session: &mut McpSession<'_>, components: Value) {
    session
        .call("ecs_spawn", json!({ "components": components }))
        .unwrap();
}

fn pawn(session: &mut McpSession<'_>, player: u8) {
    spawn(
        session,
        json!({ "Pawn": { "player": player }, "Transform": {}, "Velocity": {} }),
    );
}

fn seconds(s: u64) -> u64 {
    s * u64::from(SESSION_TICK_HZ)
}

#[test]
fn a_scripted_bot_walks_a_session_pawn_through_its_input() {
    let mut registry = registry();
    let mut session = McpSession::open(&mut registry, "bots").unwrap();
    pawn(&mut session, 0);
    let world = SessionWorld::new(session, vec![0], SANDBOX_MOVE).unwrap();
    let script = BotScript {
        name: "an L".into(),
        waypoints: vec![
            Waypoint {
                at: [6.0, 0.0, 0.0],
                radius: 0.2,
                wait_ticks: 0,
            },
            Waypoint {
                at: [6.0, 0.0, 4.0],
                radius: 0.2,
                wait_ticks: 0,
            },
        ],
        looped: false,
    };
    let settings = BotSettings::default();
    let mut run = BotRun::new(world, 1, move || {
        vec![Box::new(StuckDetector::new(&settings, SESSION_TICK_HZ)) as Box<dyn Detector>]
    })
    .with_bot(0, Box::new(ScriptedBot::new(script)));
    let report = run.run(seconds(5), &settings).unwrap();
    assert!(report.findings.is_empty(), "{:?}", report.findings);
    let end = run.world().observe(0).pose.0;
    assert!(
        (end.x - 6.0).abs() < 0.3 && (end.z - 4.0).abs() < 0.3,
        "{end:?}"
    );
    // Every frame went in through the session's input path, logged for replay.
    let mut world = run.into_world();
    let log = world.session().call_log();
    let injected = log.iter().filter(|c| c.tool == "input_inject").count();
    assert_eq!(injected as u64, seconds(5));
}

#[test]
fn an_unreachable_objective_is_a_soft_lock() {
    let settings = BotSettings {
        soft_lock_s: 2.0,
        ..BotSettings::default()
    };
    let play = |reachable: bool| {
        let mut registry = registry();
        let mut session = McpSession::open(&mut registry, "bots").unwrap();
        pawn(&mut session, 0);
        spawn(
            &mut session,
            json!({ "Objective": { "id": "open.vault", "reachable": reachable } }),
        );
        spawn(
            &mut session,
            json!({ "Objective": { "id": "done.already", "done": true, "reachable": false } }),
        );
        let world = SessionWorld::new(session, vec![0], SANDBOX_MOVE).unwrap();
        let mut run = BotRun::new(world, 1, move || {
            vec![Box::new(SoftLockDetector::new(&settings, SESSION_TICK_HZ)) as Box<dyn Detector>]
        })
        // A restore rewinds the world and the detectors with it, so soft-locks are for bots
        // that play on, as goal-driven ones do; this one walks to a marker and waits.
        .with_bot(
            0,
            Box::new(ScriptedBot::new(BotScript {
                name: "to the vault".into(),
                waypoints: vec![Waypoint {
                    at: [2.0, 0.0, 0.0],
                    radius: 0.2,
                    wait_ticks: 0,
                }],
                looped: false,
            })),
        );
        run.run(seconds(3), &settings).unwrap().findings
    };
    let findings = play(false);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].kind, FindingKind::SoftLock);
    assert_eq!(findings[0].identity, ["soft_lock", "open.vault"]);
    assert!(play(true).is_empty());
}

#[test]
fn an_explorer_plays_a_session_past_the_snapshots_it_keeps() {
    let mut registry = registry();
    let mut session = McpSession::open(&mut registry, "bots").unwrap();
    pawn(&mut session, 0);
    let world = SessionWorld::new(session, vec![0], SANDBOX_MOVE)
        .unwrap()
        .with_navigable_cells(400, 1.0);
    let settings = BotSettings::default();
    let mut run =
        BotRun::new(world, 7, Vec::new).with_bot(0, Box::new(ExplorerBot::for_settings(&settings)));
    let report = run.run(seconds(60), &settings).unwrap();
    // A session keeps its last 16 snapshots; the explorer took more and went on returning.
    assert!(report.snapshots > 16, "{report:?}");
    assert!(report.restores > 10, "{report:?}");
    let coverage = report.coverage[0].2.unwrap();
    assert!(coverage > 0.1, "{coverage}");
}

const TWO_ROOMS: &str = "
    #######
    #S...S#
    #######
";

#[test]
fn a_run_seats_one_restoring_bot() {
    let settings = BotSettings::default();
    let mut run = BotRun::new(FixtureMap::parse(TWO_ROOMS), 1, Vec::new)
        .with_bot(0, Box::new(ExplorerBot::new()))
        .with_bot(1, Box::new(ExplorerBot::new()));
    let refused = run.run(10, &settings).unwrap_err();
    assert!(refused.contains("restore"), "{refused}");
}

/// The fixture with every tick ten times over its budget.
struct Slow(FixtureMap);

impl BotWorld for Slow {
    fn setup(&self) -> BotSetup {
        self.0.setup()
    }
    fn players(&self) -> Vec<u8> {
        self.0.players()
    }
    fn tick(&self) -> u64 {
        self.0.tick()
    }
    fn observe(&self, player: u8) -> euc_verify_bots::BotObservation {
        self.0.observe(player)
    }
    fn detector_view(&self, player: u8) -> DetectorObservation {
        let mut view = self.0.detector_view(player);
        view.tick_ms = view.tick_budget_ms * 10.0;
        view
    }
    fn step(&mut self, inputs: &[(u8, InputFrame)]) -> Result<(), String> {
        self.0.step(inputs)
    }
    fn snapshot(&mut self) -> Option<SnapshotId> {
        self.0.snapshot()
    }
    fn restore(&mut self, id: SnapshotId) -> bool {
        self.0.restore(id)
    }
}

#[test]
fn a_hitch_is_reported_once_per_world() {
    let settings = BotSettings::default();
    let mut run = BotRun::new(Slow(FixtureMap::parse(TWO_ROOMS)), 1, move || {
        vec![Box::new(HitchDetector::new(&settings)) as Box<dyn Detector>]
    });
    let report = run.run(5, &settings).unwrap();
    assert_eq!(report.findings.len(), 5, "{:?}", report.findings);
    assert!(report.findings.iter().all(|f| f.kind == FindingKind::Hitch));
}

/// A session whose first `session_observe` after a `session_restore` fails.
struct BlindAfterRestore<S> {
    inner: S,
    blind: bool,
}

impl<S: HeadlessSession> HeadlessSession for BlindAfterRestore<S> {
    fn step(&mut self, ticks: u64) -> Result<Stepped, VerifyError> {
        self.inner.step(ticks)
    }

    fn call(&mut self, tool: &str, args: Value) -> Result<Value, VerifyError> {
        if tool == "session_restore" {
            self.blind = true;
        } else if tool == "session_observe" && std::mem::take(&mut self.blind) {
            return Err(VerifyError::Session("the observer is down".into()));
        }
        self.inner.call(tool, args)
    }

    fn count(&mut self, with: &[String]) -> Result<u64, VerifyError> {
        self.inner.count(with)
    }

    fn close(&mut self) -> Result<(), VerifyError> {
        self.inner.close()
    }

    fn call_log(&self) -> Vec<CallRecord> {
        self.inner.call_log()
    }
}

/// Counts its resets, which a run makes after every restore.
struct Resets(std::sync::Arc<std::sync::atomic::AtomicU32>);

impl Detector for Resets {
    fn name(&self) -> &'static str {
        "resets"
    }

    fn observe(
        &mut self,
        _obs: &DetectorObservation,
        _tick: u64,
    ) -> Option<euc_verify_bots::FindingDraft> {
        None
    }

    fn reset(&mut self) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// VER-25: a restore that rewinds the world but whose views cannot be read is still a restore:
/// the run resets its detectors, and the failed read ends the run at the next step.
#[test]
fn a_restore_whose_refresh_fails_still_resets_the_detectors() {
    let mut registry = registry();
    let mut session = McpSession::open(&mut registry, "bots").unwrap();
    pawn(&mut session, 0);
    let session = BlindAfterRestore {
        inner: session,
        blind: false,
    };
    let world = SessionWorld::new(session, vec![0], SANDBOX_MOVE).unwrap();
    let resets = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let counted = resets.clone();
    let settings = BotSettings::default();
    let mut run = BotRun::new(world, 7, move || {
        vec![Box::new(Resets(counted.clone())) as Box<dyn Detector>]
    })
    .with_bot(0, Box::new(ExplorerBot::for_settings(&settings)));
    let error = run.run(seconds(30), &settings).unwrap_err();
    assert!(error.contains("after a restore"), "{error}");
    assert!(error.contains("the observer is down"), "{error}");
    assert_eq!(resets.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// VER-25: the same session and bot, run twice, give the same report.
#[test]
fn a_session_run_twice_gives_the_same_report() {
    let play = || {
        let mut registry = registry();
        let mut session = McpSession::open(&mut registry, "bots").unwrap();
        pawn(&mut session, 0);
        let world = SessionWorld::new(session, vec![0], SANDBOX_MOVE)
            .unwrap()
            .with_navigable_cells(400, 1.0);
        let settings = BotSettings::default();
        let mut run = BotRun::new(world, 7, move || {
            vec![Box::new(StuckDetector::new(&settings, SESSION_TICK_HZ)) as Box<dyn Detector>]
        })
        .with_bot(0, Box::new(ExplorerBot::for_settings(&settings)));
        let report = run.run(seconds(20), &settings).unwrap();
        let end = run.world().observe(0).pose.0;
        // Wall time differs between runs; everything else is the play.
        (
            report.ticks,
            format!("{:?}", report.findings),
            format!("{:?}", report.coverage),
            report.snapshots,
            report.restores,
            (end.x.to_bits(), end.y.to_bits(), end.z.to_bits()),
        )
    };
    let first = play();
    assert!(first.4 > 0, "the explorer restored: {first:?}");
    assert_eq!(first, play());
}
