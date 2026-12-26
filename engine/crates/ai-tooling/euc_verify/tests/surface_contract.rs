//! The `SurfaceContract` gate (VER-27): every example of every tool `euc_engine_mcp` serves,
//! run on a registry of its own over an empty project folder, with each output checked against
//! the tool's output schema from the catalogue export. Refusals are held to
//! `verify/surface_contract.ron`; `EUC_BLESS=1` rewrites it.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use euc_agent_surface::Grants;
use euc_verify::surface::{
    catalogue_output_schemas, run_surface_contract, ContractBaseline, Fixture,
};
use serde_json::json;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../..")
}

/// What the examples name and a fresh registry opens first: `s1` and `n1` are the first session
/// and network simulation a registry opens, and `0v1` the first entity, which the vehicle tools'
/// examples need to be a vehicle that has had its first tick. The narrative examples' `m1` has no fixture: a
/// mission run needs a mission, which an empty project does not have.
fn fixtures() -> Vec<Fixture> {
    vec![
        Fixture {
            serves: "",
            arg: "session",
            prefix: "s",
            tool: "session_open",
            args: json!({}),
        },
        Fixture {
            serves: "",
            arg: "session",
            prefix: "n",
            tool: "netsim_open",
            args: json!({"clients": 4, "seed": 7}),
        },
        Fixture {
            serves: "vehicles_",
            arg: "entity",
            prefix: "0v1",
            tool: "vehicles_spawn",
            args: json!({"session": "s1", "desc": "car", "at": [0.0, 0.6, 0.0]}),
        },
        Fixture {
            serves: "vehicles_",
            arg: "entity",
            prefix: "0v1",
            tool: "session_step",
            args: json!({"session": "s1", "ticks": 1}),
        },
    ]
}

#[test]
fn every_tool_example_runs_in_a_fresh_session() {
    let scratch = std::env::temp_dir().join(format!("euc-surface-contract-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    let made = AtomicUsize::new(0);
    let fresh = || {
        let root = scratch.join(made.fetch_add(1, Ordering::Relaxed).to_string());
        std::fs::create_dir_all(&root).unwrap();
        euc_engine_mcp::engine_registry(&root, Grants::all()).unwrap()
    };
    let catalogue = euc_engine_mcp::engine_registry(&scratch.join("catalogue"), Grants::all())
        .unwrap()
        .export_catalogue("");
    let schemas = catalogue_output_schemas(&catalogue);

    let started = std::time::Instant::now();
    let report = run_surface_contract(fresh, &fixtures(), |tool| schemas.get(tool.name).cloned());
    let elapsed = started.elapsed();
    let _ = std::fs::remove_dir_all(&scratch);
    println!("{} in {:.1} s", report.summary(), elapsed.as_secs_f64());
    assert!(report.runs.len() > 200, "{} examples", report.runs.len());

    let baseline_path = repo().join("verify/surface_contract.ron");
    let baseline = ContractBaseline::load(&baseline_path).unwrap();
    let baseline = if std::env::var("EUC_BLESS").as_deref() == Ok("1") {
        let blessed = baseline.from_runs(&report.runs);
        std::fs::write(&baseline_path, blessed.to_ron()).unwrap();
        blessed
    } else {
        baseline
    };
    let failures = report.failures(&baseline);
    assert!(
        failures.is_empty(),
        "{} SurfaceContract failures:\n{}",
        failures.len(),
        failures
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// MCP-38: a real tool's output is checked against the schema it declares. `kernel_status`
/// passes its own schema, and fails one that requires a field its output does not have.
#[test]
fn a_real_tools_output_is_checked_against_its_declared_schema() {
    use euc_agent_surface::contract_examples;
    use euc_verify::surface::{run_example, Outcome};

    let root = std::env::temp_dir().join(format!("euc-surface-real-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let registry = || euc_engine_mcp::engine_registry(&root, Grants::all()).unwrap();
    let tool = registry()
        .tools()
        .into_iter()
        .find(|tool| tool.name == "kernel_status")
        .cloned()
        .unwrap();
    let declared = tool
        .output
        .clone()
        .expect("kernel_status declares its output");
    let example = contract_examples(&tool).remove(0);
    let outcome = run_example(
        &mut registry(),
        &tool,
        &example,
        &fixtures(),
        Some(&declared),
    );
    assert_eq!(outcome, Outcome::Checked);
    let mut broken = declared.clone();
    broken["required"] = json!(["no_such_field"]);
    let outcome = run_example(&mut registry(), &tool, &example, &fixtures(), Some(&broken));
    assert!(
        matches!(outcome, Outcome::BrokeSchema { .. }),
        "{outcome:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}
