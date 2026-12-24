//! ADB-15: what a cook extracted is found by `asset_search` in another process.

use std::path::{Path, PathBuf};
use std::process::Command;

use euc_agent_surface::{CallContext, Grants, Permission, Registry};
use euc_asset_db::CACHE_PATH;
use euc_asset_pipeline::{encode_png, AssetSurface};
use serde_json::{json, Value};

struct Project(PathBuf);

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Cooks the project in a process of its own.
fn cook(root: &Path) {
    let out = Command::new(env!("CARGO_BIN_EXE_eucalyptus-cook"))
        .args(["cook", "--project"])
        .arg(root)
        .arg("--content")
        .arg(root.join("content"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The paths `asset_search` finds, with only `asset.read`.
fn search(root: &Path, text: &str) -> Vec<String> {
    let mut registry = Registry::new(Grants::only([Permission::AssetRead]));
    registry.register(AssetSurface::new(root)).unwrap();
    let found = registry
        .call(
            "asset_search",
            &json!({ "text": text }),
            &CallContext::new("test"),
        )
        .unwrap()
        .value;
    let paths = found["results"].as_array().unwrap().iter();
    paths
        .map(|hit| Value::as_str(&hit["path"]).unwrap().to_string())
        .collect()
}

#[test]
fn asset_search_finds_what_another_process_cooked() {
    let root = std::env::temp_dir().join(format!("euc-fresh-search-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let project = Project(root.clone());
    let root = &project.0;
    std::fs::create_dir_all(root.join("content")).unwrap();
    let write = |name: &str, width: u32| {
        let png = encode_png(width, 4, &vec![90; width as usize * 16]).unwrap();
        std::fs::write(root.join("content").join(name), png).unwrap();
    };
    write("wall.png", 2048);
    write("floor.png", 64);
    cook(root);
    assert_eq!(search(root, "2048px"), ["wall.png"]);
    assert_eq!(search(root, "64x4"), ["floor.png"]);

    // Other bytes: the old size is not found, and the new one is after the next cook. The
    // search wrote nothing.
    let cache = std::fs::read(root.join("content").join(CACHE_PATH)).unwrap();
    write("wall.png", 1024);
    assert!(search(root, "2048px").is_empty());
    assert!(search(root, "1024px").is_empty());
    assert!(cache == std::fs::read(root.join("content").join(CACHE_PATH)).unwrap());
    cook(root);
    assert_eq!(search(root, "1024px"), ["wall.png"]);
}
