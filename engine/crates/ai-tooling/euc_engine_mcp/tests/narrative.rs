//! The `narrative_*` surface (NARR-06): validate missions, run the sample heist with the bot,
//! read the journal, skip to a checkpoint, and the debug-only flag tool. The expected responses
//! are written out here: they are the tools' goldens.

use std::fs;
use std::path::{Path, PathBuf};

use euc_agent_surface::{CallContext, Grants, Permission, Registry, ToolError};
use euc_engine_mcp::NarrativeSurface;
use serde_json::{json, Value};

const HEIST: &str = include_str!("../../../gameplay/euc_narrative/tests/data/heist.mquest");

fn project(name: &str) -> PathBuf {
    let root =
        std::env::temp_dir().join(format!("euc_mcp_narrative_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("content/missions")).unwrap();
    fs::write(root.join("content/missions/heist.mquest"), HEIST).unwrap();
    root
}

fn registry(root: &Path, grants: Grants, debug: bool) -> Registry {
    let mut registry = Registry::new(grants);
    registry
        .register(NarrativeSurface::with_debug(root, debug))
        .unwrap();
    registry
}

fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
    registry
        .call(tool, &args, &CallContext::new("test"))
        .map(|out| out.value)
}

#[test]
fn validate_missions_finds_broken_ones() {
    let root = project("validate");
    let mut reg = registry(&root, Grants::only([Permission::AssetRead]), false);
    assert_eq!(
        call(&mut reg, "narrative_validate_missions", json!({})).unwrap(),
        json!({ "checked": 1, "ok": true, "findings": [], "warnings": [] })
    );
    let looped = HEIST.replace("(61, 70)", "(61, 70), (61, 50)");
    fs::write(root.join("content/missions/loop.mquest"), looped).unwrap();
    fs::write(root.join("content/missions/torn.mquest"), "(version: 1").unwrap();
    let found = call(&mut reg, "narrative_validate_missions", json!({})).unwrap();
    assert_eq!(found["checked"], 3);
    assert_eq!(found["ok"], false);
    let findings = found["findings"].as_array().unwrap();
    assert_eq!(findings[0]["path"], "content/missions/loop.mquest");
    assert!(
        findings[0]["message"]
            .as_str()
            .unwrap()
            .contains("cycle through node"),
        "{found}"
    );
    assert_eq!(findings[1]["path"], "content/missions/torn.mquest");
    assert_eq!(found["warnings"], json!([]));
    let _ = fs::remove_dir_all(&root);
}

/// NARR-14: a mission with more objectives than a replicated journal carries cooks, and the
/// validator warns about it without failing it.
#[test]
fn validate_missions_warns_about_too_many_objectives() {
    let root = project("too_many");
    let extra: String = (4..=65)
        .map(|id| format!("        (id: {id}, text: 2003, optional: true),\n"))
        .collect();
    let crowded = HEIST.replace(
        "        (id: 3, text: 2003, optional: true),\n",
        &format!("        (id: 3, text: 2003, optional: true),\n{extra}"),
    );
    assert_ne!(crowded, HEIST);
    fs::write(root.join("content/missions/crowded.mquest"), crowded).unwrap();
    let mut reg = registry(&root, Grants::only([Permission::AssetRead]), false);
    let found = call(&mut reg, "narrative_validate_missions", json!({})).unwrap();
    assert_eq!(found["checked"], 2, "{found}");
    assert_eq!(found["ok"], true, "{found}");
    assert_eq!(found["findings"], json!([]));
    let warnings = found["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{found}");
    assert_eq!(warnings[0]["path"], "content/missions/crowded.mquest");
    assert!(
        warnings[0]["message"]
            .as_str()
            .unwrap()
            .starts_with("65 objectives: a replicated journal carries at most 64"),
        "{found}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn run_read_and_skip_the_sample_mission() {
    let root = project("run");
    let mut reg = registry(&root, Grants::all(), false);
    let to_checkpoint = call(
        &mut reg,
        "narrative_run_mission",
        json!({ "mission_asset": "content/missions/heist.mquest", "choices": { "7": 1 }, "stop_at_checkpoint": true }),
    )
    .unwrap();
    assert_eq!(to_checkpoint["run"], "m1");
    assert_eq!(to_checkpoint["end"], json!({ "checkpoint": 1 }));
    assert_eq!(
        to_checkpoint["steps"],
        json!([
            { "node": null, "event": "Start", "effects": ["SetLayer { layer: QuestKey(14296292120870232896), loaded: true }"] },
            { "node": 20, "event": "Item { item: QuestKey(854259585327550732), count: 3 }", "effects": [] },
            { "node": 21, "event": "Overlap(QuestKey(6254521499542971552))", "effects": ["StartSequence(QuestKey(3958597013162063985))", "Checkpoint(1)"] },
        ])
    );
    let journal = call(&mut reg, "narrative_read_journal", json!({ "run": "m1" })).unwrap();
    assert_eq!(journal["state"], "active");
    assert_eq!(journal["checkpoints"], json!([1]));
    assert_eq!(journal["armed"], json!([22, 50]));
    assert_eq!(
        journal["objectives"],
        json!([
            { "id": 1, "state": "complete", "count": 3, "need": 3, "optional": false },
            { "id": 2, "state": "complete", "count": 1, "need": 1, "optional": false },
            { "id": 3, "state": "active", "count": 0, "need": 1, "optional": true },
        ])
    );

    // On to the end, then back to the checkpoint: the journal is as it was there.
    let end = call(
        &mut reg,
        "narrative_skip_to_checkpoint",
        json!({ "run": "m1" }),
    )
    .unwrap();
    assert_eq!(end["end"], "succeeded");
    let back = call(
        &mut reg,
        "narrative_skip_to_checkpoint",
        json!({ "run": "m1", "checkpoint": 1 }),
    )
    .unwrap();
    assert_eq!(back["end"], json!({ "checkpoint": 1 }));
    assert_eq!(back["journal"]["journal_hash"], journal["journal_hash"]);

    // The same run again gives the same hash; the other answer fails.
    let again = call(
        &mut reg,
        "narrative_run_mission",
        json!({ "mission": HEIST, "choices": { "7": 1 } }),
    )
    .unwrap();
    assert_eq!(again["run"], "m2");
    assert_eq!(again["end"], "succeeded");
    let loud = call(
        &mut reg,
        "narrative_run_mission",
        json!({ "mission_asset": "content/missions/heist.mquest" }),
    )
    .unwrap();
    assert_eq!(loud["end"], "failed");

    for (tool, bad) in [
        ("narrative_run_mission", json!({})),
        (
            "narrative_run_mission",
            json!({ "mission_asset": "../heist.mquest" }),
        ),
        (
            "narrative_run_mission",
            json!({ "mission": "(version: 1)" }),
        ),
        (
            "narrative_run_mission",
            json!({ "mission": HEIST, "choices": { "seven": 1 } }),
        ),
        ("narrative_read_journal", json!({ "run": "m9" })),
        ("narrative_skip_to_checkpoint", json!({ "run": "x" })),
    ] {
        assert!(call(&mut reg, tool, bad.clone()).is_err(), "{tool} {bad}");
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn set_flag_is_debug_only_and_needs_world_write() {
    let root = project("flag");
    let release = registry(&root, Grants::all(), false);
    assert!(!release
        .tools()
        .iter()
        .any(|t| t.name == "narrative_set_flag"));
    let mut reg = registry(&root, Grants::all(), true);
    call(
        &mut reg,
        "narrative_run_mission",
        json!({ "mission_asset": "content/missions/heist.mquest", "max_steps": 1 }),
    )
    .unwrap();
    let door = call(
        &mut reg,
        "narrative_set_flag",
        json!({ "run": "m1", "kind": "overlap", "name": "vault_door" }),
    )
    .unwrap();
    assert_eq!(door["effects"], json!([]));
    assert_eq!(door["journal"]["objectives"][1]["state"], "complete");
    let coins = call(
        &mut reg,
        "narrative_set_flag",
        json!({ "run": "m1", "kind": "item", "name": "coin", "count": 3 }),
    )
    .unwrap();
    assert_eq!(coins["journal"]["checkpoint"], 1);
    assert!(call(
        &mut reg,
        "narrative_set_flag",
        json!({ "run": "m1", "kind": "teleport", "name": "x" })
    )
    .is_err());
    let mut readers = registry(&root, Grants::read_only(), true);
    assert!(call(
        &mut readers,
        "narrative_set_flag",
        json!({ "run": "m1", "name": "x" })
    )
    .is_err());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_engine_server_serves_narrative() {
    let root = project("served");
    let mut registry = euc_engine_mcp::engine_registry(&root, Grants::all()).unwrap();
    let namespaces = call(&mut registry, "surface_namespaces", json!({})).unwrap();
    let narrative = namespaces["namespaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["name"] == "narrative")
        .expect("narrative is listed");
    // Tests build with debug assertions, so the flag tool is there; the two challenge tools are
    // served too (NARR-18).
    assert_eq!(
        narrative["tools"],
        if cfg!(debug_assertions) { 7 } else { 6 }
    );
    let _ = fs::remove_dir_all(&root);
}
