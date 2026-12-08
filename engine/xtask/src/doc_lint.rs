//! Two ci steps that keep checks `xtask ci` did not run from regressing unseen (BUILD-36):
//! `xtask rustdoc`, the workspace's docs with every rustdoc warning an error, and
//! `xtask fuzz-clippy`, clippy over the fuzz workspace with the engine's toolchain.

use std::path::Path;
use std::process::Command;

/// Crates documented alone as well, because the workspace build turns on a feature that hides a
/// broken link in their default build: `euc_reflect`'s `project-files` (BUILD-36).
pub const DOCUMENTED_ALONE: &[&str] = &["euc_reflect"];

pub const RUSTDOC_USAGE: &str = "cargo run -p xtask -- rustdoc [--manifest-path <Cargo.toml>]";
pub const FUZZ_CLIPPY_USAGE: &str =
    "cargo run -p xtask -- fuzz-clippy [--manifest-path <Cargo.toml>]";

fn cargo() -> std::ffi::OsString {
    std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
}

/// Runs `command`, failing with `what` and its exit status.
fn run(mut command: Command, what: &str) -> Result<(), String> {
    let status = command
        .status()
        .map_err(|err| format!("{what}: could not run cargo: {err}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{what} failed ({status})"))
    }
}

/// `cargo doc --no-deps --workspace` with `RUSTDOCFLAGS=-D warnings` for the workspace at
/// `manifest`, then each of `alone` by itself (`-p`), so a link only its own default features
/// break is caught too. `target_dir` overrides cargo's, for a fixture.
pub fn rustdoc(manifest: &Path, alone: &[&str], target_dir: Option<&Path>) -> Result<(), String> {
    let doc = |extra: &[&str]| {
        let mut command = Command::new(cargo());
        command
            .args(["doc", "--no-deps", "--manifest-path"])
            .arg(manifest)
            .args(extra)
            .env("RUSTDOCFLAGS", "-D warnings");
        if let Some(dir) = target_dir {
            command.arg("--target-dir").arg(dir);
        }
        command
    };
    run(doc(&["--workspace"]), "rustdoc over the workspace")?;
    for package in alone {
        run(
            doc(&["-p", package]),
            &format!("rustdoc of {package} alone"),
        )?;
    }
    Ok(())
}

/// `cargo clippy --manifest-path <manifest> --all-targets -- -D warnings`, run with the
/// toolchain of the current folder: the fuzz workspace's pinned nightly has no clippy, so ci
/// runs it from `engine/` with the engine's.
pub fn fuzz_clippy(manifest: &Path, target_dir: Option<&Path>) -> Result<(), String> {
    let mut command = Command::new(cargo());
    command.args(["clippy", "--manifest-path"]).arg(manifest);
    if let Some(dir) = target_dir {
        command.arg("--target-dir").arg(dir);
    }
    command.args(["--all-targets", "--", "-D", "warnings"]);
    run(command, "clippy over the fuzz workspace")
}

/// `--manifest-path <file>`, or `default`.
pub fn manifest_arg(args: &[String], default: &Path) -> Result<std::path::PathBuf, String> {
    match args {
        [] => Ok(default.to_path_buf()),
        [flag, path] if flag == "--manifest-path" => Ok(path.into()),
        _ => Err("expected no arguments or --manifest-path <Cargo.toml>".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-crate workspace in a scratch folder, with `lib` as its `src/lib.rs`.
    fn fixture(name: &str, lib: &str) -> euc_verify_harness::ScratchDir {
        let dir = euc_verify_harness::scratch_dir(name);
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(
            dir.path().join("Cargo.toml"),
            format!(
                "[package]\nname = \"{}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
                name.replace('-', "_")
            ),
        )
        .unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), lib).unwrap();
        dir
    }

    #[test]
    #[cfg_attr(miri, ignore)]
    fn rustdoc_fails_on_a_broken_intra_doc_link() {
        let broken = fixture(
            "xtask-rustdoc-broken",
            "//! See [`Missing`].\n\n/// A thing.\npub struct Thing;\n",
        );
        let manifest = broken.path().join("Cargo.toml");
        let target = broken.path().join("target");
        let err = rustdoc(&manifest, &[], Some(&target)).unwrap_err();
        assert!(err.contains("rustdoc over the workspace"), "{err}");
        // Fixed, it passes; a package named alone is documented too.
        std::fs::write(
            broken.path().join("src/lib.rs"),
            "//! See [`Thing`].\n\n/// A thing.\npub struct Thing;\n",
        )
        .unwrap();
        rustdoc(&manifest, &["xtask_rustdoc_broken"], Some(&target)).unwrap();
    }

    #[test]
    #[cfg_attr(miri, ignore)]
    fn fuzz_clippy_fails_on_a_lint() {
        // `new_without_default`, the lint `RawServer` had.
        let linted = fixture(
            "xtask-fuzz-clippy",
            "pub struct Raw;\n\nimpl Raw {\n    pub fn new() -> Self {\n        Raw\n    }\n}\n",
        );
        let manifest = linted.path().join("Cargo.toml");
        let target = linted.path().join("target");
        let err = fuzz_clippy(&manifest, Some(&target)).unwrap_err();
        assert!(err.contains("clippy over the fuzz workspace"), "{err}");
        std::fs::write(
            linted.path().join("src/lib.rs"),
            "#[derive(Default)]\npub struct Raw;\n\nimpl Raw {\n    pub fn new() -> Self {\n        Raw\n    }\n}\n",
        )
        .unwrap();
        fuzz_clippy(&manifest, Some(&target)).unwrap();
    }

    #[test]
    fn the_manifest_argument() {
        let default = Path::new("fuzz/Cargo.toml");
        assert_eq!(manifest_arg(&[], default).unwrap(), default);
        let given = ["--manifest-path".to_string(), "x/Cargo.toml".to_string()];
        assert_eq!(
            manifest_arg(&given, default).unwrap(),
            Path::new("x/Cargo.toml")
        );
        assert!(manifest_arg(&["--nope".to_string()], default).is_err());
    }
}
