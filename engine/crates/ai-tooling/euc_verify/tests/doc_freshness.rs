//! The `DocFreshness` gate's agent-surface check (VER-27): every module spec's "Agent surface"
//! table against engine-mcp's checked-in catalogue export, held to `verify/doc_freshness.ron`.
//! `euc_engine_mcp_client`'s own test keeps `catalogue.json` equal to what the server serves.
//! `EUC_BLESS=1` rewrites the baseline.

use std::path::PathBuf;

use euc_verify::freshness::{
    catalogue_tools, check_surfaces, find_gaps, spec_surfaces, FreshnessBaseline,
};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../..")
}

#[test]
fn every_agent_surface_table_matches_the_catalogue() {
    let root = repo();
    let catalogue_path = root.join("engine/crates/ai-tooling/euc_engine_mcp_client/catalogue.json");
    let catalogue: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&catalogue_path).unwrap()).unwrap();
    let tools = catalogue_tools(&catalogue);
    assert!(tools.len() > 100, "{} tools in catalogue.json", tools.len());
    let specs = spec_surfaces(&root.join("docs/game-engine/modules")).unwrap();
    assert!(
        specs.len() > 40,
        "{} specs with an agent-surface table",
        specs.len()
    );

    let baseline_path = root.join("verify/doc_freshness.ron");
    let baseline = FreshnessBaseline::load(&baseline_path).unwrap();
    if std::env::var("EUC_BLESS").as_deref() == Ok("1") {
        let blessed = FreshnessBaseline::from_gaps(&find_gaps(&specs, &tools));
        std::fs::write(&baseline_path, blessed.to_ron()).unwrap();
        return;
    }
    let failures = check_surfaces(&specs, &tools, &baseline);
    let gaps = find_gaps(&specs, &tools);
    println!(
        "doc-freshness: {} specs name {} tools; {} not built yet, {} catalogue tools in no spec",
        specs.len(),
        specs.iter().map(|s| s.tools.len()).sum::<usize>(),
        gaps.unbuilt.len(),
        gaps.undocumented.len(),
    );
    assert!(
        failures.is_empty(),
        "{} DocFreshness failures:\n{}",
        failures.len(),
        failures
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    );
}
