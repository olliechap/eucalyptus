//! REFL-23: the schema and cvar export tools `xtask codegen` runs. Each tool, run twice, writes
//! the same bytes; the merged registry holds every adopter's functions and each crate's file
//! only its own; the cvar export is the module settings catalogue.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use euc_script_engine_api::{
    crate_registry, engine_registry, schema_files, ADOPTERS, CVARS_FILE, MERGED_REGISTRY_FILE,
};
use euc_verify_harness::ScratchDir;

fn scratch(name: &str) -> ScratchDir {
    euc_verify_harness::scratch_dir_in(
        &Path::new(env!("CARGO_TARGET_TMPDIR")).join("euc_script_engine_api"),
        name,
    )
}

/// Runs `exe --out <dir>` and returns every file it wrote, by name.
fn run(exe: &str, dir: &Path) -> Vec<(String, Vec<u8>)> {
    let status = Command::new(exe).arg("--out").arg(dir).status().unwrap();
    assert!(status.success(), "{exe} failed");
    let mut files: Vec<(String, Vec<u8>)> = fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let path: PathBuf = e.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, fs::read(&path).unwrap())
        })
        .collect();
    files.sort();
    files
}

#[test]
fn each_tool_writes_the_same_bytes_twice() {
    for (exe, name) in [
        (env!("CARGO_BIN_EXE_euc-schema"), "schema"),
        (env!("CARGO_BIN_EXE_euc-cvar-export"), "cvars"),
    ] {
        let (a, b) = (scratch(&format!("{name}_a")), scratch(&format!("{name}_b")));
        let first = run(exe, a.path());
        assert!(!first.is_empty(), "{name} wrote nothing");
        assert_eq!(first, run(exe, b.path()), "{name} differs between runs");
    }
}

#[test]
fn the_merged_registry_holds_each_crates_own_file() {
    let files = schema_files();
    let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
    let mut want: Vec<String> = ADOPTERS
        .iter()
        .map(|(n, _)| format!("{n}.registry.json"))
        .collect();
    want.push(MERGED_REGISTRY_FILE.to_string());
    want.sort();
    assert_eq!(names, want);
    let functions = |text: &str| -> Vec<String> {
        let doc: serde_json::Value = serde_json::from_str(text).unwrap();
        doc["functions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["path"].as_str().unwrap().to_string())
            .collect()
    };
    let merged = &files
        .iter()
        .find(|(n, _)| n == MERGED_REGISTRY_FILE)
        .unwrap()
        .1;
    let merged = functions(merged);
    assert_eq!(merged.len(), engine_registry().functions().count());
    let mut total = 0;
    for (name, _) in ADOPTERS {
        let own = crate_registry(name).unwrap();
        let text = &files
            .iter()
            .find(|(n, _)| *n == format!("{name}.registry.json"))
            .unwrap()
            .1;
        let listed = functions(text);
        assert_eq!(listed.len(), own.functions().count(), "{name}");
        assert!(listed.iter().all(|f| merged.contains(f)), "{name}");
        total += listed.len();
    }
    assert_eq!(total, merged.len(), "every function belongs to one crate");
    assert!(crate_registry("not_a_crate").is_none());
}

#[test]
fn the_cvar_export_is_the_settings_catalogue() {
    let dir = scratch("cvars_catalogue");
    run(env!("CARGO_BIN_EXE_euc-cvar-export"), dir.path());
    let doc: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.path().join(CVARS_FILE)).unwrap()).unwrap();
    assert_eq!(doc["format"], "euc.reflect.cvar_export");
    let gi = doc["cvars"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "r.gi.method")
        .expect("lighting's GI method is a cvar");
    assert_eq!(gi["module"], "lighting-gi");
    assert_eq!(gi["type"], "choice");
    assert!(!gi["choices"].as_array().unwrap().is_empty());
}
