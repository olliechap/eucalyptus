//! `xtask build --profile <name>` (BUILD-07): one Cargo build from a profile in
//! `ci/profiles.ron`, after the shipping checks. `xtask build --row <name>` (BUILD-13) builds a
//! native row of `ci/release-matrix.ron`: its profile with its target, so every check below runs
//! for that triple. A cross build needs the target's standard library and C toolchain installed.
//!
//! A shipping server profile resolves each crate it builds from `cargo metadata` and refuses one
//! that links a `client` or `tool` crate. Every shipping profile also reads each crate's
//! resolved feature graph from `cargo tree` and refuses a dev-only or test-only feature anywhere
//! in it (BUILD-16, BUILD-24), and every graph set a crate it builds declares must have fresh
//! compiled code (SCRIPT-24, `xtask check-graphs`). `--dry-run` prints the Cargo command and stops.
//! `--time` builds twice, clean and then after touching one source file, and writes the two
//! wall times to `target/build-times/<profile>.json`; a person copies them into
//! `verify/baselines` when the reference machine runs it.

use std::path::Path;
use std::process::Command;
use std::time::Instant;

use euc_build::{BuildHost, BuildProfile, BuildSettings, CargoPlan, ReleaseKind};

use crate::server;

pub struct BuildArgs {
    /// Empty when `--row` names the build: the row's profile is used.
    pub profile: String,
    /// `--row`: a row of `ci/release-matrix.ron`.
    pub row: Option<String>,
    pub packages: Vec<String>,
    pub dry_run: bool,
    pub time: bool,
}

impl BuildArgs {
    pub fn parse(args: Vec<String>) -> Result<Self, String> {
        let mut out = Self {
            profile: String::new(),
            row: None,
            packages: Vec::new(),
            dry_run: false,
            time: false,
        };
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--profile" => out.profile = args.next().ok_or("--profile needs a name")?,
                "--row" => out.row = Some(args.next().ok_or("--row needs a name")?),
                "-p" | "--package" => out.packages.push(args.next().ok_or("-p needs a crate")?),
                "--dry-run" => out.dry_run = true,
                "--time" => out.time = true,
                other => return Err(format!("build: unknown argument {other}")),
            }
        }
        if out.profile.is_empty() && out.row.is_none() {
            return Err("build: --profile <name> or --row <name> is required".into());
        }
        Ok(out)
    }
}

/// The machine this runs on, building the workspace at `root`.
pub fn host(root: &Path) -> BuildHost {
    BuildHost::detect(root)
}

/// The shipping checks and the Cargo plan for `args`.
pub fn plan(root: &Path, args: &BuildArgs) -> Result<(BuildProfile, CargoPlan), String> {
    let profile = match &args.row {
        Some(row) => row_profile(root, row, &args.profile)?,
        None => BuildProfile::get(root, &args.profile)?,
    };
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
        profile.check_features(
            &ship_tree(&profile, packages),
            crate::ship_features::cargo_tree(root),
        )?;
        // Graphs compiled to Rust are fresh: a shipping build refuses stale code rather than
        // falling back to the interpreter (SCRIPT-24).
        let graphs = crate::graphs::Args {
            manifest: None,
            packages: packages.to_vec(),
        };
        println!("{}", crate::graphs::check(root, &graphs, false)?);
    }
    let plan = profile.plan(&args.packages, &BuildSettings::load(root), &host(root));
    Ok((profile, plan))
}

/// The profile that builds the release row `name`, with the row's target: the matrix is checked
/// first, and a Web row or a `--profile` naming another profile is refused.
fn row_profile(root: &Path, name: &str, asked: &str) -> Result<BuildProfile, String> {
    let matrix = crate::release::load_checked(root)?;
    let row = matrix.row(name).ok_or_else(|| {
        let names: Vec<&str> = matrix.rows.iter().map(|r| r.name.as_str()).collect();
        format!(
            "{} has no row {name}; the rows are {}",
            euc_build::RELEASE_MATRIX,
            names.join(", ")
        )
    })?;
    if row.kind == ReleaseKind::Web {
        return Err(format!(
            "row {name} is a Web row, built by `xtask web`, not by `xtask build`"
        ));
    }
    // The matrix check holds a native row to name a profile.
    let wanted = row.profile.as_deref().unwrap_or_default();
    if !asked.is_empty() && asked != wanted {
        return Err(format!(
            "row {name} is built by profile {wanted}, not {asked}"
        ));
    }
    let mut profile = BuildProfile::get(root, wanted)?;
    profile.target = Some(row.target.clone());
    Ok(profile)
}

/// The build of `packages` with the profile's features and target, as the shipping feature
/// check lists it.
fn ship_tree<'a>(profile: &'a BuildProfile, packages: &'a [String]) -> euc_build::ShipTree<'a> {
    euc_build::ShipTree {
        manifest: None,
        packages,
        target: profile.target.as_deref(),
        features: &profile.features,
        no_default_features: profile.no_default_features,
        locked: true,
    }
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

    fn row_args(args: &[&str]) -> BuildArgs {
        BuildArgs::parse(args.iter().map(|a| a.to_string()).collect()).unwrap()
    }

    #[test]
    fn build_row_arguments_parse() {
        let args = row_args(&["--row", "windows-x86_64", "--dry-run"]);
        assert_eq!(args.row.as_deref(), Some("windows-x86_64"));
        assert!(args.profile.is_empty() && args.dry_run);
        assert!(BuildArgs::parse(vec!["--row".into()]).is_err());
        // A row and its own profile build; another profile, a Web row or an unknown row do not.
        let args = row_args(&["--row", "windows-x86_64", "--profile", "server-ship"]);
        let err = plan(&root(), &args).unwrap_err();
        assert_eq!(
            err,
            "row windows-x86_64 is built by profile client-ship, not server-ship"
        );
        let err = plan(&root(), &row_args(&["--row", "web-wasm32"])).unwrap_err();
        assert!(err.contains("built by `xtask web`"), "{err}");
        let err = plan(&root(), &row_args(&["--row", "macos-x86_64"])).unwrap_err();
        assert!(err.contains("has no row macos-x86_64"), "{err}");
    }

    #[test]
    fn every_release_row_passes_its_shipping_checks() {
        let matrix = euc_build::ReleaseMatrix::load(&root()).unwrap();
        let mut native = 0;
        for row in &matrix.rows {
            if row.kind == ReleaseKind::Web {
                continue;
            }
            native += 1;
            let mut args = row_args(&["--row", &row.name]);
            if native == 1 {
                // Naming the row's own profile too is allowed.
                args.profile = row.profile.clone().unwrap();
            }
            let (profile, plan) =
                plan(&root(), &args).unwrap_or_else(|err| panic!("{}: {err}", row.name));
            assert_eq!(Some(&profile.name), row.profile.as_ref());
            assert!(profile.ships, "{}", row.name);
            let at = plan
                .args
                .iter()
                .position(|a| a == "--target")
                .unwrap_or_else(|| panic!("{}: no --target in {:?}", row.name, plan.args));
            assert_eq!(plan.args[at + 1], row.target);
        }
        assert_eq!(native, 5);
    }

    #[test]
    fn the_feature_check_reads_the_profiles_target() {
        // euc_memory takes windows-sys only on Windows: a cross build's tree has it, and a
        // Linux build's does not, so each is checked against its own dependencies (R6).
        let mut profile = BuildProfile::get(&root(), "client-ship").unwrap();
        let packages = ["euc_memory".to_string()];
        profile.target = Some("x86_64-pc-windows-msvc".into());
        let listing = |profile: &BuildProfile| {
            crate::ship_features::cargo_tree(&root())(ship_tree(profile, &packages).listing_args())
                .unwrap()
        };
        let windows = listing(&profile);
        profile.target = Some("x86_64-unknown-linux-gnu".into());
        let linux = listing(&profile);
        assert!(windows.contains("windows-sys"), "{windows}");
        assert!(!linux.contains("windows-sys"), "{linux}");
    }
}
