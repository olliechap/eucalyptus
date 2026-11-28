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

/// What the examples name and a fresh registry opens first: `s1`, `n1` and `m1` are the first
/// session, network simulation and mission run a registry opens.
fn fixtures() -> Vec<Fixture> {
    vec![
        Fixture {
            arg: "session",
            prefix: "s",
            tool: "session_open",
            args: json!({}),
        },
        Fixture {
            arg: "session",
            prefix: "n",
            tool: "netsim_open",
            args: json!({"clients": 4, "seed": 7}),
        },
        Fixture {
            arg: "run",
            prefix: "m",
            tool: "narrative_run_mission",
            args: json!({}),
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
    if std::env::var("EUC_BLESS").as_deref() == Ok("1") {
        std::fs::write(&baseline_path, baseline.from_runs(&report.runs).to_ron()).unwrap();
    }
    let failures = report.failures(&if std::env::var("EUC_BLESS").as_deref() == Ok("1") {
        baseline.from_runs(&report.runs)
    } else {
        baseline
    });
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
