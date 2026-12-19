//! `xtask release-matrix [--json]` (BUILD-13): loads `ci/release-matrix.ron`, checks it against
//! `ci/profiles.ron` and the triples `rustc --print target-list` knows, and prints it.
//! `xtask build --row <name>` builds a native row (`build.rs`); `xtask web` builds the web row.

use std::path::Path;
use std::process::Command;

use euc_build::{BuildProfile, ReleaseKind, ReleaseMatrix};

pub const USAGE: &str = "cargo run -p xtask -- release-matrix [--json]";

/// The triples the workspace's rustc knows, run in `root` so the toolchain file applies.
pub fn known_targets(root: &Path) -> Result<Vec<String>, String> {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let out = Command::new(rustc)
        .args(["--print", "target-list"])
        .current_dir(root)
        .output()
        .map_err(|err| format!("rustc --print target-list: {err}"))?;
    if !out.status.success() {
        return Err(format!(
            "rustc --print target-list failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(String::from)
        .collect())
}

/// The workspace's release matrix, checked against its profiles and rustc's triples.
pub fn load_checked(root: &Path) -> Result<ReleaseMatrix, String> {
    let matrix = ReleaseMatrix::load(root)?;
    let profiles = BuildProfile::load_all(root)?;
    let targets = known_targets(root)?;
    let targets: Vec<&str> = targets.iter().map(String::as_str).collect();
    matrix
        .check(&profiles, &targets)
        .map_err(|err| format!("{}:\n{err}", euc_build::RELEASE_MATRIX))?;
    Ok(matrix)
}

pub fn run(root: &Path, args: Vec<String>) -> Result<(), String> {
    let json = match args.as_slice() {
        [] => false,
        [flag] if flag == "--json" => true,
        _ => return Err(format!("usage: {USAGE}")),
    };
    let matrix = load_checked(root)?;
    if json {
        let text = serde_json::to_string_pretty(&matrix).map_err(|err| err.to_string())?;
        println!("{text}");
        return Ok(());
    }
    let width = matrix.rows.iter().map(|r| r.name.len()).max().unwrap_or(0);
    for row in &matrix.rows {
        let profile = row.profile.as_deref().unwrap_or("(xtask web)");
        println!(
            "{:width$}  {:6}  {:12}  {}",
            row.name,
            format!("{:?}", row.kind),
            profile,
            row.target
        );
    }
    let native = matrix.triples(&[ReleaseKind::Client, ReleaseKind::Server]);
    println!(
        "release matrix: {} rows, {} native triples",
        matrix.rows.len(),
        native.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
    }

    #[test]
    fn the_engine_release_matrix_passes_its_check() {
        let matrix = load_checked(&root()).unwrap();
        assert_eq!(matrix.rows.len(), 6);
        assert!(run(&root(), vec!["--fast".into()]).is_err());
    }

    #[test]
    fn the_web_row_is_the_browser_target() {
        let matrix = ReleaseMatrix::load(&root()).unwrap();
        assert_eq!(
            matrix.triples(&[ReleaseKind::Web]),
            [crate::server::WEB_TARGET]
        );
        assert_eq!(crate::server::WEB_TARGET, crate::web::TARGET);
    }
}
