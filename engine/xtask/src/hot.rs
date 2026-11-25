//! `xtask hot-build`, `xtask check-hot-reload`, `xtask codegen` and `xtask schema` (BUILD-09).
//!
//! `hot-build -p <plugin> [--with <crate>]...` builds a plugin crate's library in the dev
//! profile, copies it to `target/hot/<plugin>/` under a name of its own, reads the build
//! fingerprint back out of it and writes `report.json` beside it. `check-hot-reload [-p <crate>]`
//! lints plugin crates (every workspace crate whose library is a `cdylib` or `dylib` when none
//! is named) for statics, thread-locals and `'static` borrows. `codegen` runs
//! `euc_build::codegen::CODEGEN_STEPS` in order and writes the stamp when all of them ran;
//! a step whose tool is not built yet fails with the crate and spec that owns it.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use euc_build::codegen::{self, CodegenOutcome, CodegenStamp, CodegenStep, CODEGEN_DIR};
use euc_build::hot::{self, HotBuild, HotBuildReport, HOT_DIR};
use euc_build::{BuildSettings, CargoPlan};
use serde_json::Value;

use crate::server;

/// A workspace crate, as much of it as these commands need.
struct Member {
    name: String,
    dir: PathBuf,
    /// The library target's name and whether it builds a `cdylib` or `dylib`.
    lib: Option<(String, bool)>,
    bins: Vec<String>,
}

fn members(json: &Value) -> Result<Vec<Member>, String> {
    let ids: Vec<&str> = json["workspace_members"]
        .as_array()
        .ok_or("cargo metadata has no workspace_members")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let packages = json["packages"]
        .as_array()
        .ok_or("cargo metadata has no packages")?;
    let mut out = Vec::new();
    for package in packages {
        if !ids.contains(&package["id"].as_str().unwrap_or_default()) {
            continue;
        }
        let manifest = PathBuf::from(package["manifest_path"].as_str().unwrap_or_default());
        let mut lib = None;
        let mut bins = Vec::new();
        for target in package["targets"].as_array().into_iter().flatten() {
            let kinds: Vec<&str> = target["kind"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let name = target["name"].as_str().unwrap_or_default().to_string();
            if kinds.contains(&"bin") {
                bins.push(name);
            } else if kinds
                .iter()
                .any(|k| matches!(*k, "lib" | "rlib" | "cdylib" | "dylib"))
            {
                let dynamic = kinds.iter().any(|k| matches!(*k, "cdylib" | "dylib"));
                lib = Some((name, dynamic));
            }
        }
        out.push(Member {
            name: package["name"].as_str().unwrap_or_default().to_string(),
            dir: manifest.parent().map(Path::to_path_buf).unwrap_or_default(),
            lib,
            bins,
        });
    }
    Ok(out)
}

fn cargo() -> std::ffi::OsString {
    std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
}

/// The target directory Cargo builds into.
fn target_dir(json: &Value, root: &Path) -> PathBuf {
    json["target_directory"]
        .as_str()
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"))
}

pub fn hot_build(root: &Path, args: Vec<String>) -> Result<HotBuildReport, String> {
    let mut package = None;
    let mut with = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-p" | "--package" => package = Some(args.next().ok_or("-p needs a crate")?),
            "--with" => with.push(args.next().ok_or("--with needs a crate")?),
            other => return Err(format!("hot-build: unknown argument {other}")),
        }
    }
    let package = package.ok_or("hot-build: -p <plugin crate> is required")?;
    let json = server::metadata(root)?;
    let member = members(&json)?
        .into_iter()
        .find(|m| m.name == package)
        .ok_or_else(|| format!("hot-build: {package} is not a workspace crate"))?;
    let Some((lib_name, true)) = member.lib else {
        return Err(format!(
            "hot-build: {package} does not build a cdylib or dylib library, so it is not a plugin crate"
        ));
    };
    let build = HotBuild { package, with };
    let mut plan = CargoPlan {
        args: build.cargo_args(),
        env: Vec::new(),
    };
    let settings = BuildSettings::load(&root.join(".."));
    let host = crate::build::host(root);
    if settings.sccache && host.sccache_installed {
        plan.env.push(("RUSTC_WRAPPER".into(), "sccache".into()));
    }
    println!("cargo {}", plan.args.join(" "));
    let started = Instant::now();
    let status = Command::new(cargo())
        .args(&plan.args)
        .envs(plan.env.iter().map(|(k, v)| (k, v)))
        .current_dir(root)
        .status()
        .map_err(|err| format!("could not run cargo: {err}"))?;
    let build_ms = started.elapsed().as_millis() as u64;
    if !status.success() {
        return Err(format!("hot-build: building {} failed", build.package));
    }
    let built = target_dir(&json, root)
        .join("debug")
        .join(hot::library_file(&lib_name));
    let bytes = std::fs::read(&built)
        .map_err(|err| format!("hot-build: could not read {}: {err}", built.display()))?;
    let header = hot::find_plugin_header(&bytes).ok_or_else(|| {
        format!(
            "hot-build: {} has no plugin header; does the crate call euc_script::export_plugin!?",
            built.display()
        )
    })?;
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let dir = root.join(HOT_DIR).join(&build.package);
    std::fs::create_dir_all(&dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    let serial = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default();
    let library = dir.join(hot::hot_copy_name(&lib_name, serial));
    std::fs::copy(&built, &library)
        .map_err(|err| format!("hot-build: copying to {}: {err}", library.display()))?;
    let names: Vec<String> = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    for stale in hot::stale_copies(&lib_name, &names) {
        let _ = std::fs::remove_file(dir.join(stale));
    }
    let report = HotBuildReport {
        package: build.package.clone(),
        library,
        abi_version: header.abi_version,
        fingerprint: header.fingerprint_hex(),
        build_ms,
    };
    let path = HotBuildReport::path(&root, &build.package);
    std::fs::write(&path, report.to_json())
        .map_err(|err| format!("hot-build: writing {}: {err}", path.display()))?;
    Ok(report)
}

/// Lints the named crates, or every plugin crate in the workspace. Returns how many crates were
/// checked, or the findings.
pub fn check_hot_reload(root: &Path, args: Vec<String>) -> Result<usize, String> {
    let mut named = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-p" | "--package" => named.push(args.next().ok_or("-p needs a crate")?),
            other => return Err(format!("check-hot-reload: unknown argument {other}")),
        }
    }
    let members = members(&server::metadata(root)?)?;
    let chosen: Vec<&Member> = if named.is_empty() {
        members
            .iter()
            .filter(|m| matches!(m.lib, Some((_, true))))
            .collect()
    } else {
        named
            .iter()
            .map(|name| {
                members
                    .iter()
                    .find(|m| &m.name == name)
                    .ok_or_else(|| format!("check-hot-reload: {name} is not a workspace crate"))
            })
            .collect::<Result<_, _>>()?
    };
    let mut findings = Vec::new();
    for member in &chosen {
        let mut files = Vec::new();
        rust_files(&member.dir.join("src"), &mut files);
        files.sort();
        for file in files {
            let text = std::fs::read_to_string(&file)
                .map_err(|err| format!("{}: {err}", file.display()))?;
            let shown = file.strip_prefix(root).unwrap_or(&file);
            findings.extend(hot::lint_source(shown, &text));
        }
    }
    if findings.is_empty() {
        Ok(chosen.len())
    } else {
        Err(findings
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n"))
    }
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Runs `steps` in order; every step runs even after one fails, so one run names every missing
/// tool. Writes the stamp only when all of them ran.
pub fn codegen(root: &Path, steps: &[CodegenStep]) -> Result<CodegenStamp, CodegenStamp> {
    let members = members(&server::metadata(root).map_err(|err| CodegenStamp {
        commit: String::new(),
        steps: vec![("metadata".into(), CodegenOutcome::Failed(err))],
    })?)
    .unwrap_or_default();
    let commit = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(root)
        .output()
        .ok()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .unwrap_or_default();
    let mut stamp = CodegenStamp {
        commit,
        steps: Vec::new(),
    };
    for step in steps {
        println!("== codegen {}", step.name);
        let built = members
            .iter()
            .any(|m| m.name == step.package && m.bins.iter().any(|b| b == step.bin));
        let outcome = if !built {
            CodegenOutcome::Missing(step.missing())
        } else {
            let started = Instant::now();
            match Command::new(cargo())
                .args(step.cargo_args(root))
                .current_dir(root)
                .status()
            {
                Ok(status) if status.success() => CodegenOutcome::Ran {
                    ms: started.elapsed().as_millis() as u64,
                },
                Ok(status) => CodegenOutcome::Failed(format!("{} exited {status}", step.bin)),
                Err(err) => CodegenOutcome::Failed(format!("could not run cargo: {err}")),
            }
        };
        match &outcome {
            CodegenOutcome::Ran { ms } => println!("{} ok in {ms} ms", step.name),
            CodegenOutcome::Failed(why) | CodegenOutcome::Missing(why) => eprintln!("{why}"),
        }
        stamp.steps.push((step.name.into(), outcome));
    }
    if !stamp.ok() {
        return Err(stamp);
    }
    let dir = root.join(CODEGEN_DIR);
    let _ = std::fs::create_dir_all(&dir);
    if let Err(err) = std::fs::write(dir.join(CodegenStamp::FILE), stamp.to_json()) {
        eprintln!("codegen: could not write the stamp: {err}");
    }
    Ok(stamp)
}

/// Every codegen step, or only the schema export.
pub fn codegen_steps(schema_only: bool) -> &'static [CodegenStep] {
    if schema_only {
        std::slice::from_ref(codegen::schema_step())
    } else {
        codegen::CODEGEN_STEPS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn members_tell_plugin_crates_and_tools_apart() {
        let json = serde_json::json!({
            "workspace_members": ["a", "b"],
            "packages": [
                {"id": "a", "name": "my_game", "manifest_path": "/ws/games/my_game/Cargo.toml",
                 "targets": [{"kind": ["cdylib"], "name": "my_game"}]},
                {"id": "b", "name": "euc_reflect", "manifest_path": "/ws/euc_reflect/Cargo.toml",
                 "targets": [{"kind": ["lib"], "name": "euc_reflect"},
                             {"kind": ["bin"], "name": "euc-schema"}]},
                {"id": "c", "name": "serde", "manifest_path": "/reg/serde/Cargo.toml",
                 "targets": [{"kind": ["lib"], "name": "serde"}]}
            ]
        });
        let members = members(&json).unwrap();
        assert_eq!(members.len(), 2, "only workspace crates");
        assert_eq!(members[0].lib, Some(("my_game".into(), true)));
        assert_eq!(members[0].dir, PathBuf::from("/ws/games/my_game"));
        assert_eq!(members[1].lib, Some(("euc_reflect".into(), false)));
        assert_eq!(members[1].bins, ["euc-schema"]);
    }
}
