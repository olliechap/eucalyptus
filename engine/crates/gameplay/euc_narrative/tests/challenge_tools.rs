//! NARR-16: the challenge tools of the `narrative_*` surface: validate every `.mchal` under
//! `content/`, and run one headless with scripted racers. Courses are generated.

use std::fs;
use std::path::{Path, PathBuf};

use euc_agent_surface::{check_contract, CallContext, Grants, Permission, Registry, ToolError};
use euc_narrative::challenge::{
    ChallengeSource, GateOrder, GateShape, GateSource, PickupSource, Scoring, WinCondition,
    CHALLENGE_VERSION,
};
use euc_narrative::NarrativeSurface;
use euc_reflect::LocKey;
use serde_json::{json, Value};

fn gate(x: f64, z: f64, next: Vec<u32>) -> GateSource {
    GateSource {
        position: [x, 0.0, z],
        shape: GateShape::Plane {
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            half_width_m: 10.0,
            half_height_m: 5.0,
        },
        bonus_s: 0.0,
        next,
        points: 1,
    }
}

/// A fork: gate 0, then gate 1 (x −40) or gate 2 (x +40), then gate 3; a pickup on the right.
fn fork() -> ChallengeSource {
    ChallengeSource {
        version: CHALLENGE_VERSION,
        name: "test.tools.fork".into(),
        title: LocKey(1),
        order: GateOrder::Sequential,
        laps: 1,
        gates: vec![
            gate(0.0, -100.0, vec![1, 2]),
            gate(-40.0, -200.0, vec![3]),
            gate(40.0, -200.0, Vec::new()),
            gate(0.0, -300.0, Vec::new()),
        ],
        grid: Vec::new(),
        countdown_s: 1.0,
        time_limit_s: None,
        leash: None,
        win: WinCondition::Place { at_most: 1 },
        tiers: Vec::new(),
        rewards: Vec::new(),
        on_win: None,
        on_lose: None,
        scoring: Scoring::Points,
        pickups: vec![PickupSource {
            position: [20.0, 0.0, -150.0],
            radius_m: 4.0,
            half_height_m: 5.0,
            points: 10,
            bonus_s: 0.0,
        }],
    }
}

fn project(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "euc_narrative_challenge_tools_{name}_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("content/races")).unwrap();
    fs::write(
        root.join("content/races/fork.mchal"),
        fork().to_ron().unwrap(),
    )
    .unwrap();
    root
}

fn registry(root: &Path, grants: Grants) -> Registry {
    let mut registry = Registry::new(grants);
    registry
        .register(NarrativeSurface::with_debug(root, false).with_challenge_tools())
        .unwrap();
    registry
}

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|out| out.value)
}

#[test]
fn validate_challenges_finds_broken_ones() {
    let root = project("validate");
    let mut reg = registry(&root, Grants::only([Permission::AssetRead]));
    assert_eq!(
        call(&mut reg, "narrative_validate_challenges", json!({})).unwrap(),
        json!({ "checked": 1, "ok": true, "findings": [] })
    );
    let mut backwards = fork();
    backwards.gates[2].next = vec![1];
    fs::write(
        root.join("content/races/backwards.mchal"),
        backwards.to_ron().unwrap(),
    )
    .unwrap();
    fs::create_dir_all(root.join("content/deep/er")).unwrap();
    fs::write(root.join("content/deep/er/torn.mchal"), "(version: 2").unwrap();
    // Missions are not challenges.
    fs::write(root.join("content/races/not.mquest"), "(").unwrap();
    let found = call(&mut reg, "narrative_validate_challenges", json!({})).unwrap();
    assert_eq!(found["checked"], 3, "{found}");
    assert_eq!(found["ok"], false);
    let findings = found["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 2);
    assert_eq!(findings[0]["path"], "content/deep/er/torn.mchal");
    assert_eq!(findings[1]["path"], "content/races/backwards.mchal");
    assert!(
        findings[1]["message"]
            .as_str()
            .unwrap()
            .contains("gate 2: a next gate must be a later gate"),
        "{found}"
    );
    // Session tools need their own permission.
    assert!(call(&mut reg, "narrative_run_challenge", json!({})).is_err());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn run_challenge_reports_the_result_and_route() {
    let root = project("run");
    let mut reg = registry(&root, Grants::all());
    let out = call(
        &mut reg,
        "narrative_run_challenge",
        json!({
            "challenge_asset": "content/races/fork.mchal",
            "racers": [{ "speed_mps": 20, "branch": 1 }, { "speed_mps": 25 }],
        }),
    )
    .unwrap();
    assert_eq!(out["challenge"], "test.tools.fork");
    assert_eq!(out["ended_by"], "finish");
    let result = &out["result"];
    assert_eq!(result["scoring"], "points");
    assert_eq!(result["tick_hz"], 60);
    let racers = result["racers"].as_array().unwrap();
    // Slot 0 takes the right branch through the pickup: 13 points beats the faster slot 1's 3.
    assert_eq!(racers[0]["route"], json!([0, 2, 3]));
    assert_eq!(racers[0]["score"], 13);
    assert_eq!(racers[0]["status"], "finished");
    assert_eq!(racers[0]["place"], 1);
    assert_eq!(racers[1]["route"], json!([0, 1, 3]));
    assert_eq!(racers[1]["score"], 3);
    assert_eq!(racers[1]["place"], 2);
    assert_eq!(result["won"], true);
    assert_eq!(racers[0]["splits_ms"].as_array().unwrap().len(), 3);
    // It starts 5 m behind gate 0: 0.25 s at 20 m/s.
    assert_eq!(racers[0]["splits_ms"][0], 250);
    assert!(out["ghost_bytes"].as_u64().unwrap() > 38);
    assert!(out["result_bytes"].as_u64().unwrap() > 38);
    assert_eq!(out["result_blake3"].as_str().unwrap().len(), 64);
    // A run that cannot finish is ended at max_ticks.
    let short = call(
        &mut reg,
        "narrative_run_challenge",
        json!({ "challenge": fork().to_ron().unwrap(), "max_ticks": 100 }),
    )
    .unwrap();
    assert_eq!(short["ended_by"], "max_ticks");
    assert_eq!(short["ticks"], 100);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn run_challenge_is_the_same_twice() {
    let root = project("twice");
    let mut reg = registry(&root, Grants::all());
    let args = json!({
        "challenge_asset": "content/races/fork.mchal",
        "racers": [{ "speed_mps": 17.3 }, { "speed_mps": 21.9, "branch": 1 }, { "speed_mps": 9 }],
        "subject": 2,
        "tick_hz": 30,
    });
    let a = call(&mut reg, "narrative_run_challenge", args.clone()).unwrap();
    let b = call(&mut reg, "narrative_run_challenge", args).unwrap();
    assert_eq!(a, b);
    assert_eq!(a["result"]["subject"], 2);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn run_challenge_refuses_bad_input() {
    let root = project("refuse");
    let mut reg = registry(&root, Grants::all());
    let both = json!({ "challenge_asset": "content/races/fork.mchal", "challenge": "()" });
    for args in [
        json!({}),
        both,
        json!({ "challenge_asset": "../outside.mchal" }),
        json!({ "challenge_asset": "content/races/missing.mchal" }),
        json!({ "challenge": "(version: 2" }),
        json!({ "challenge_asset": "content/races/fork.mchal", "subject": 3 }),
        json!({ "challenge_asset": "content/races/fork.mchal", "racers": [] }),
    ] {
        assert!(
            call(&mut reg, "narrative_run_challenge", args.clone()).is_err(),
            "{args}"
        );
    }
    // More racers than a grid holds.
    let mut gridded = fork();
    gridded.grid = vec![euc_narrative::challenge::GridSlot {
        position: [0.0, 0.0, 5.0],
        yaw_deg: 0.0,
    }];
    let refused = call(
        &mut reg,
        "narrative_run_challenge",
        json!({ "challenge": gridded.to_ron().unwrap(), "racers": [{}, {}] }),
    );
    assert!(refused.is_err());
    let _ = fs::remove_dir_all(&root);
}

/// The engine server does not serve the challenge tools yet (NARR-18): a surface offers them
/// only when built with them, and their examples keep their input schemas.
#[test]
fn the_challenge_tools_are_offered_only_when_asked_for() {
    let root = project("offered");
    let mut plain = Registry::new(Grants::all());
    plain
        .register(NarrativeSurface::with_debug(&root, false))
        .unwrap();
    assert!(plain.tool("narrative_run_challenge").is_none());
    assert!(call(&mut plain, "narrative_validate_challenges", json!({})).is_err());
    let reg = registry(&root, Grants::all());
    for name in ["narrative_validate_challenges", "narrative_run_challenge"] {
        let tool = reg.tool(name).unwrap();
        assert!(check_contract(tool).is_empty(), "{name}");
    }
    let _ = fs::remove_dir_all(&root);
}
