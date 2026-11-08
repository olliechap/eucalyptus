//! Tool contracts (MCP-09): every tool's examples are checked against its input schema, and the
//! catalogue export carries them.

use std::path::PathBuf;

use euc_agent_surface::{check_contract, contract_examples, Grants};
use euc_engine_mcp::{export_catalogue, serve_registry};

/// Tools that may fail their contract, each with the reason recorded. Empty: every tool keeps
/// its contract.
const WAIVED: &[(&str, &str)] = &[];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../..")
}

#[test]
fn every_tool_keeps_its_contract() {
    let registry = serve_registry(&root(), Grants::all()).unwrap();
    let tools = registry.tools();
    assert!(tools.len() > 100, "{} tools", tools.len());
    let mut failures = Vec::new();
    for tool in &tools {
        let problems = check_contract(tool);
        let waived = WAIVED.iter().find(|(name, _)| *name == tool.name);
        match (problems.is_empty(), waived) {
            (true, None) => {}
            (false, None) => failures.extend(problems.iter().map(ToString::to_string)),
            (true, Some(_)) => failures.push(format!(
                "{} keeps its contract now; take it off WAIVED",
                tool.name
            )),
            (false, Some((_, reason))) => assert!(!reason.trim().is_empty(), "{}", tool.name),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn waivers_name_real_tools_and_give_a_reason() {
    let registry = serve_registry(&root(), Grants::all()).unwrap();
    for (name, reason) in WAIVED {
        assert!(registry.tool(name).is_some(), "{name} is not a tool");
        assert!(!reason.trim().is_empty(), "{name} needs a reason");
    }
}

#[test]
fn the_catalogue_exports_every_tool_with_its_examples() {
    let catalogue = export_catalogue(&root()).unwrap();
    assert_eq!(
        catalogue,
        export_catalogue(&root()).unwrap(),
        "same bytes each time"
    );
    assert_eq!(catalogue["engine_build"], env!("CARGO_PKG_VERSION"));
    let namespaces = catalogue["namespaces"].as_array().unwrap();
    let names: Vec<&str> = namespaces
        .iter()
        .map(|n| n["name"].as_str().unwrap())
        .collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted);
    for namespace in ["asset", "ecs", "engine", "session", "surface", "tasks"] {
        assert!(names.contains(&namespace), "{namespace}");
    }

    let registry = euc_engine_mcp::engine_registry(&root(), Grants::all()).unwrap();
    let exported: usize = namespaces
        .iter()
        .map(|n| n["tools"].as_array().unwrap().len())
        .sum();
    assert_eq!(exported, registry.tools().len());
    for namespace in namespaces {
        for tool in namespace["tools"].as_array().unwrap() {
            let name = tool["name"].as_str().unwrap();
            let desc = registry.tool(name).unwrap();
            let examples = tool["examples"].as_array().unwrap();
            assert!(!examples.is_empty(), "{name} exports no example");
            assert_eq!(examples.len(), contract_examples(desc).len(), "{name}");
            assert_eq!(tool["version"], desc.version, "{name}");
            assert_eq!(tool["input"], desc.input, "{name}");
        }
    }
    let module = namespaces.iter().find(|n| n["name"] == "engine").unwrap()["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "engine_module")
        .unwrap()
        .clone();
    assert_eq!(module["examples"][0]["args"]["name"], "ecs");
}

#[test]
fn a_tool_with_arguments_shows_its_examples_to_discovery() {
    // Calls are audited under the project, so this one runs in a scratch folder.
    let scratch = std::env::temp_dir().join(format!("euc-mcp-contract-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).unwrap();
    let mut registry = serve_registry(&scratch, Grants::all()).unwrap();
    let ctx = euc_agent_surface::CallContext::new("test");
    let out = registry
        .call(
            "surface_describe",
            &serde_json::json!({ "namespace": "kernel" }),
            &ctx,
        )
        .unwrap();
    let step = out.value["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "kernel_step_ticks")
        .unwrap()
        .clone();
    assert_eq!(step["examples"][0]["args"]["count"], 10);
    let _ = std::fs::remove_dir_all(&scratch);
}

/// NETC-08: the engine's server lists the `netcode_*` tools, and with no client, server or
/// endpoint attached (its sessions run no networking) each refuses with `not_found`.
#[test]
fn the_netcode_tools_are_listed_and_refuse_with_nothing_attached() {
    let mut registry = serve_registry(&root(), Grants::all()).unwrap();
    let names: Vec<&str> = registry
        .tools()
        .iter()
        .map(|t| t.name)
        .filter(|n| n.starts_with("netcode_"))
        .collect();
    assert_eq!(
        names,
        [
            "netcode_buffers",
            "netcode_capture",
            "netcode_clock",
            "netcode_hit",
            "netcode_hitreg_scenario",
            "netcode_inject_latency",
            "netcode_prediction",
        ]
    );
    for (tool, args) in [
        ("netcode_clock", serde_json::json!({})),
        ("netcode_buffers", serde_json::json!({})),
        ("netcode_prediction", serde_json::json!({})),
        ("netcode_hit", serde_json::json!({ "match_tick": 1 })),
        (
            "netcode_inject_latency",
            serde_json::json!({ "profile": "lan" }),
        ),
        ("netcode_capture", serde_json::json!({})),
    ] {
        let err = registry
            .call(tool, &args, &euc_agent_surface::CallContext::new("test"))
            .unwrap_err();
        assert!(
            matches!(err, euc_agent_surface::ToolError::NotFound { .. }),
            "{tool}: {err}"
        );
    }
}

/// NETC-19: the server attaches the hit-registration runner, which runs a scene of its own; a
/// run capped short of the script says it was cut short.
#[test]
fn the_hitreg_scenario_runs_on_a_scene_of_its_own() {
    let mut registry = serve_registry(&root(), Grants::all()).unwrap();
    let out = registry
        .call(
            "netcode_hitreg_scenario",
            &serde_json::json!({ "scenario": "strafe_chest", "profile": "lan", "players": 2, "max_ticks": 60 }),
            &euc_agent_surface::CallContext::new("test"),
        )
        .unwrap()
        .value;
    assert_eq!(out["ticks"], 60);
    assert_eq!(out["truncated"], true);
    assert_eq!(out["shooters"].as_array().unwrap().len(), 1);
    let refused = registry
        .call(
            "netcode_hitreg_scenario",
            &serde_json::json!({ "scenario": "strafe_chest", "tick_hz": 128, "players": 150 }),
            &euc_agent_surface::CallContext::new("test"),
        )
        .unwrap_err();
    assert!(refused.to_string().contains("P7"), "{refused}");
}
