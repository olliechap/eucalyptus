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
        "catalogue.json is out of date; from the project root run\n  {}",
        euc_engine_mcp_client::REFRESH
    );
}

/// MCP-33: an integer argument's bounds are whole numbers: `resource_read`'s `offset` has
/// minimum `0`, not `0.0`.
#[test]
fn integer_arguments_have_integer_bounds() {
    let crate_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let served = euc_engine_mcp::export_catalogue(&crate_dir.join("../../../..")).unwrap();
    let mut found = false;
    let mut checked = 0;
    let mut walk = vec![&served];
    while let Some(v) = walk.pop() {
        match v {
            Value::Object(map) => {
                if map.get("type").and_then(Value::as_str) == Some("integer") {
                    for key in ["minimum", "maximum"] {
                        if let Some(bound) = map.get(key) {
                            assert!(bound.is_i64() || bound.is_u64(), "{key} {bound} in {v}");
                            checked += 1;
                        }
                    }
                }
                if map.get("name").and_then(Value::as_str) == Some("resource_read") {
                    let offset = &map["input"]["properties"]["offset"]["minimum"];
                    assert_eq!(offset.as_i64(), Some(0), "{offset}");
                    found = true;
                }
                walk.extend(map.values());
            }
            Value::Array(items) => walk.extend(items),
            _ => {}
        }
    }
    assert!(found, "resource_read is in the catalogue");
    assert!(checked > 10, "{checked} integer bounds");
}
