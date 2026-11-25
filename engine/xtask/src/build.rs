//! `xtask build --profile <name>` (BUILD-07): one Cargo build from a profile in
//! `ci/profiles.ron`, after the shipping checks.
//!
//! A shipping server profile resolves each crate it builds from `cargo metadata` and refuses one
//! that links a `client` or `tool` crate. Every shipping profile also reads each crate's
//! resolved feature graph from `cargo tree` and refuses a dev-only feature anywhere in it
//! (BUILD-16). `--dry-run` prints the Cargo command and stops.
//! `--time` builds twice, clean and then after touching one source file, and writes the two
//! wall times to `target/build-times/<profile>.json`; a person copies them into
//! `verify/baselines` when the reference machine runs it.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use euc_build::{BuildHost, BuildPaths, BuildProfile, BuildSettings, CargoPlan};

use crate::server;

pub struct BuildArgs {
    pub profile: String,
    pub packages: Vec<String>,
    pub dry_run: bool,
    pub time: bool,
}

impl BuildArgs {
    pub fn parse(args: Vec<String>) -> Result<Self, String> {
        let mut out = Self {
            profile: String::new(),
            packages: Vec::new(),
            dry_run: false,
            time: false,
        };
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--profile" => out.profile = args.next().ok_or("--profile needs a name")?,
                "-p" | "--package" => out.packages.push(args.next().ok_or("-p needs a crate")?),
                "--dry-run" => out.dry_run = true,
                "--time" => out.time = true,
                other => return Err(format!("build: unknown argument {other}")),
            }
        }
        if out.profile.is_empty() {
            return Err("build: --profile <name> is required".into());
        }
        Ok(out)
    }
}

/// The machine this runs on, building the workspace at `root`.
pub fn host(root: &Path) -> BuildHost {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    BuildHost {
        ci: std::env::var_os("CI").is_some(),
        cores: cores.min(u16::MAX as usize) as u16,
        sccache_installed: Command::new("sccache")
            .arg("--version")
            .output()
            .is_ok_and(|out| out.status.success()),
        paths: build_paths(root),
    }
}

/// This machine's folders a shipping build remaps (PKG-15), as the environment gives them:
/// Cargo hands rustc a dependency's path under `CARGO_HOME` as set. The workspace is resolved,
/// since xtask names it through `xtask/..`, and so is a `CARGO_TARGET_DIR` outside it.
fn build_paths(root: &Path) -> BuildPaths {
    let var = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let home = var("HOME").or_else(|| var("USERPROFILE"));
    BuildPaths {
        rustup_home: var("RUSTUP_HOME").or_else(|| home.as_ref().map(|h| h.join(".rustup"))),
        cargo_home: var("CARGO_HOME").or_else(|| home.as_ref().map(|h| h.join(".cargo"))),
        workspace: Some(std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())),
        // Only when it is set: by default it is inside the workspace.
        target_dir: var("CARGO_TARGET_DIR").map(|dir| std::fs::canonicalize(&dir).unwrap_or(dir)),
        home,
    }
}

/// The shipping checks and the Cargo plan for `args`.
pub fn plan(root: &Path, args: &BuildArgs) -> Result<(BuildProfile, CargoPlan), String> {
    let profile = BuildProfile::get(root, &args.profile)?;
    if profile.ships {
        let packages = profile.packages(&args.packages);
        if packages.is_empty() {
            return Err(format!(
                "profile {} ships, so it builds named crates, not the workspace",
                profile.name
            ));
        }
        let metadata = server::metadata(root)?;
        for package in packages {
            let sides = server::closure_sides(
                &metadata,
                package,
                &profile.features,
                profile.no_default_features,
            )?;
            profile.check_closure(&sides)?;
        }
        // One tree for every crate the build compiles, since the build is one Cargo invocation
        // and features unify across its roots.
        profile.check_feature_tree(
            &packages.join(", "),
            &feature_tree(root, &profile, packages)?,
        )?;
    }
    let plan = profile.plan(&args.packages, &BuildSettings::load(root), &host(root));
    Ok((profile, plan))
}

/// `cargo tree`'s feature graph for `packages` built together with the profile's features and
/// target, for [`BuildProfile::check_feature_tree`].
pub fn feature_tree(
    root: &Path,
    profile: &BuildProfile,
    packages: &[String],
) -> Result<String, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut command = Command::new(cargo);
    command.args(["tree", "-q", "--locked", "-e", "normal,features"]);
    for package in packages {
        command.args(["-p", package]);
    }
    command
        .args(["--prefix", "depth", "-f", "{p}"])
        .current_dir(root);
    // A cross build is checked against its own target's dependencies (R6).
    if let Some(target) = &profile.target {
        command.args(["--target", target]);
    }
    if profile.no_default_features {
        command.arg("--no-default-features");
    }
    if !profile.features.is_empty() {
        command.args(["--features", &profile.features.join(",")]);
    }
    let out = command
        .output()
        .map_err(|err| format!("cargo tree: {err}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo tree -p {}: {}",
            packages.join(" -p "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    String::from_utf8(out.stdout).map_err(|err| format!("cargo tree: {err}"))
}

fn run(root: &Path, plan: &CargoPlan) -> Result<f64, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let started = Instant::now();
    let status = Command::new(cargo)
        .args(&plan.args)
        .envs(plan.env.iter().map(|(k, v)| (k, v)))
        .current_dir(root)
        .status()
        .map_err(|err| format!("cargo: {err}"))?;
    if !status.success() {
        return Err(format!("cargo {} failed", plan.args.join(" ")));
    }
    Ok(started.elapsed().as_secs_f64())
}

fn shown(plan: &CargoPlan) -> String {
    // Encoded flags are separated by 0x1f, shown as spaces.
    let env: Vec<String> = plan
        .env
        .iter()
        .map(|(k, v)| format!("{k}={} ", v.replace('\x1f', " ")))
        .collect();
    format!("{}cargo {}", env.concat(), plan.args.join(" "))
}

pub fn build(root: &Path, args: &BuildArgs) -> Result<(), String> {
    let (profile, plan) = plan(root, args)?;
    println!("build {}: {}", profile.name, shown(&plan));
    if args.dry_run {
        return Ok(());
    }
    if !args.time {
        run(root, &plan)?;
        println!("build {} ok", profile.name);
        return Ok(());
    }
    // A clean build of the profile's crates, then one after a touched source file.
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut clean = Command::new(&cargo);
    clean.arg("clean").current_dir(root);
    if profile.opt_level != euc_build::OptLevel::Zero {
        clean.arg("--release");
    }
    clean
        .status()
        .map_err(|err| format!("cargo clean: {err}"))?;
    let clean_s = run(root, &plan)?;
    let touched = root.join("crates/core/euc_math/src/lib.rs");
    let text = std::fs::read(&touched).map_err(|err| format!("{}: {err}", touched.display()))?;
    std::fs::write(&touched, &text).map_err(|err| format!("{}: {err}", touched.display()))?;
    let incremental_s = run(root, &plan)?;
    let out = root.join("target/build-times");
    std::fs::create_dir_all(&out).map_err(|err| format!("{}: {err}", out.display()))?;
    let file = out.join(format!("{}.json", profile.name));
    let host = host(root);
    let json = serde_json::json!({
        "profile": profile.name,
        "command": shown(&plan),
        "cores": host.cores,
        "sccache": plan.env.iter().any(|(k, _)| k == "RUSTC_WRAPPER"),
        "clean_s": clean_s,
        "incremental_s": incremental_s,
        "touched": "crates/core/euc_math/src/lib.rs",
    });
    std::fs::write(&file, format!("{json:#}\n"))
        .map_err(|err| format!("{}: {err}", file.display()))?;
    println!(
        "build {}: clean {clean_s:.1} s, incremental {incremental_s:.1} s; wrote {}",
        profile.name,
        file.display()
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
    fn arguments_parse() {
        let args = BuildArgs::parse(
            ["--profile", "client-ship", "-p", "my_game", "--dry-run"]
                .map(String::from)
                .to_vec(),
        )
        .unwrap();
        assert_eq!(args.profile, "client-ship");
        assert_eq!(args.packages, ["my_game"]);
        assert!(args.dry_run && !args.time);
        assert!(BuildArgs::parse(vec![]).is_err());
        assert!(BuildArgs::parse(vec!["--fast".into()]).is_err());
    }

    #[test]
    fn the_workspace_shipping_profiles_pass_their_checks() {
        for name in ["client-ship", "server-ship", "headless"] {
            let args = BuildArgs::parse(vec!["--profile".into(), name.into()]).unwrap();
            let (_, plan) = plan(&root(), &args).unwrap_or_else(|err| panic!("{name}: {err}"));
            assert_eq!(plan.args[0], "build");
        }
        // The server profile refuses a client crate named on the command line.
        let args = BuildArgs::parse(
            ["--profile", "server-ship", "-p", "euc_renderer"]
                .map(String::from)
                .to_vec(),
        )
        .unwrap();
        let err = plan(&root(), &args).unwrap_err();
        assert!(err.contains("euc_renderer (client)"), "{err}");
        // The tools host turns on tools features, the leak sampler among them: a client build
        // that ships refuses it, naming who turned each on.
        let args = BuildArgs::parse(
            ["--profile", "client-ship", "-p", "euc_engine_mcp"]
                .map(String::from)
                .to_vec(),
        )
        .unwrap();
        let err = plan(&root(), &args).unwrap_err();
        assert!(
            err.contains("euc_memory/leak-sampling (turned on by"),
            "{err}"
        );
        assert!(err.contains("euc_transport/tools (turned on by"), "{err}");
    }

    #[test]
    fn the_feature_check_reads_the_profiles_target() {
        // euc_memory takes windows-sys only on Windows: a cross build's tree has it, and a
        // Linux build's does not, so each is checked against its own dependencies (R6).
        let mut profile = BuildProfile::get(&root(), "client-ship").unwrap();
        let packages = ["euc_memory".to_string()];
        profile.target = Some("x86_64-pc-windows-msvc".into());
        let windows = feature_tree(&root(), &profile, &packages).unwrap();
        profile.target = Some("x86_64-unknown-linux-gnu".into());
        let linux = feature_tree(&root(), &profile, &packages).unwrap();
        assert!(windows.contains("windows-sys"), "{windows}");
        assert!(!linux.contains("windows-sys"), "{linux}");
    }
}
