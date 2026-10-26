//! `catalogue.json`, which the typed API is generated from, matches the tools the server serves.

use std::path::PathBuf;

use serde_json::Value;

#[test]
fn the_committed_catalogue_matches_the_server() {
    let crate_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let committed: Value =
        serde_json::from_str(&std::fs::read_to_string(crate_dir.join("catalogue.json")).unwrap())
            .unwrap();
    let served = euc_engine_mcp::export_catalogue(&crate_dir.join("../../../..")).unwrap();
    assert!(
        committed == served,
        "catalogue.json is out of date; from the project root run\n  cargo run -p euc_engine_mcp --bin eucalyptus-mcp -- catalogue --root . --out engine/crates/ai-tooling/euc_engine_mcp_client/catalogue.json"
    );
}
