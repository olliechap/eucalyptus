//! A scenario run on a real engine-mcp headless session: the sandbox's `motion` system moves a
//! crate, the state hash at tick 60 matches the one recorded on the first run, and a failing
//! assertion files a finding whose repro carries the stored call log.

use euc_agent_surface::{Grants, Registry};
use euc_engine_mcp::{EcsSurface, SessionSurface, Sessions};
use euc_verify::finding::FindingStore;
use euc_verify::scenario::{run_scenario, McpSession, Scenario};
use euc_verify::{BuildRef, FindingKind, VerifySettings};
use euc_verify_harness::euc_test;

fn sandbox_registry() -> Registry {
    let sessions = Sessions::sandbox();
    let mut registry = Registry::new(Grants::all());
    registry.register(SessionSurface(sessions.clone())).unwrap();
    registry.register(EcsSurface(sessions)).unwrap();
    registry
}

const SCENARIO: &str = r#"Scenario(
    id: "sandbox.crate_slides",
    session: (deterministic: true, seed: 7),
    duration_ticks: 150,
    calls: [
        (at_tick: 0, tool: "ecs_spawn", args: {"components": {
            "Name": "crate",
            "Transform": {"translation": [0, 0, 0]},
            "Velocity": {"linear": [60, 0, 0]},
        }}),
        (at_tick: 100, tool: "ecs_spawn", args: {"components": {"Name": "marker"}}),
    ],
    assertions: [
        EntityCount(with: ["Velocity"], min: 1, max: Some(1), at_tick: Some(0)),
        StateHashEquals(at_tick: 60, golden: "goldens/scenarios/crate_slides.60.hash"),
        EntityCount(with: ["Name"], min: 3),
    ],
)"#;

#[euc_test(tags = ["scenario"])]
fn a_scenario_runs_on_an_engine_mcp_session_and_a_failure_is_reproducible() {
    let root = std::env::temp_dir().join(format!("euc_verify_scenario_mcp_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let scenario = Scenario::parse("crate_slides.ron", SCENARIO).unwrap();
    let step = VerifySettings::default().scenario_step_ticks;
    assert_eq!(step, 60);

    // First run: no golden yet, so the hash assertion fails and says to propose one.
    let mut registry = sandbox_registry();
    let mut session = McpSession::open(&mut registry, "euc_verify").unwrap();
    let first = run_scenario(&scenario, &mut session, step, &root).unwrap();
    assert_eq!(first.ticks, 150);
    assert!(first.assertions[0].passed, "{:?}", first.assertions[0]);
    assert!(!first.assertions[1].passed);
    assert!(first.assertions[1].detail.contains("no golden hash"));

    // A person approves the hash as the golden; a second run on a fresh registry matches it.
    let golden = root.join("goldens/scenarios/crate_slides.60.hash");
    std::fs::create_dir_all(golden.parent().unwrap()).unwrap();
    std::fs::write(&golden, &first.hashes[&60]).unwrap();
    let mut registry = sandbox_registry();
    let mut session = McpSession::open(&mut registry, "euc_verify").unwrap();
    let second = run_scenario(&scenario, &mut session, step, &root).unwrap();
    assert_eq!(second.hashes, first.hashes, "the session is deterministic");
    assert!(second.assertions[1].passed, "{:?}", second.assertions[1]);
    // Two named entities, not three: the last assertion fails.
    assert!(!second.assertions[2].passed);
    assert_eq!(second.assertions[2].detail, "2 entities");
    let tools: Vec<&str> = second.calls.iter().map(|c| c.tool.as_str()).collect();
    assert_eq!(tools.first(), Some(&"session_open"));
    assert_eq!(tools.last(), Some(&"session_close"));
    assert!(second.calls.iter().all(|c| c.ok));

    let log = second.save(&root.join("run")).unwrap();
    let rerun = vec![
        "cargo".to_string(),
        "test".into(),
        "-p".into(),
        "euc_verify".into(),
        "--test".into(),
        "scenario_mcp".into(),
    ];
    let drafts = second.findings(&log.display().to_string(), &rerun);
    assert_eq!(drafts.len(), 1);
    let mut store = FindingStore::open(root.join("findings"), 200).unwrap();
    let (finding, _) = store
        .record(drafts.into_iter().next().unwrap(), &BuildRef::default())
        .unwrap();
    assert_eq!(finding.kind, FindingKind::ScenarioAssertion);
    let repro = finding.repro.unwrap();
    assert_eq!(repro.scenario.as_deref(), Some("sandbox.crate_slides"));
    assert_eq!(repro.at_tick, Some(150));
    let stored = std::fs::read_to_string(repro.call_log.unwrap()).unwrap();
    assert_eq!(stored.lines().count(), second.calls.len());
    assert!(stored.contains("session_step"));
    std::fs::remove_dir_all(&root).unwrap();
}
