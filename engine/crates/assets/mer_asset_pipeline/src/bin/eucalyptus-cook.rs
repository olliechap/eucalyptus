//! `eucalyptus-cook`: cook a project's content, check it, or run the FBX import worker.
//!
//! ```text
//! eucalyptus-cook cook [--project DIR] [--content DIR] [--target NAME] [--release] [--out DIR]
//! eucalyptus-cook validate [--project DIR] [--content DIR] [--ship]
//! eucalyptus-cook ddc-stats [--project DIR]
//! eucalyptus-cook fbx-worker
//! ```

use std::path::PathBuf;
use std::process::ExitCode;

use mer_asset_db::{AssetDb, DbSettings, Trigger};
use mer_asset_pipeline::{
    AssetError, CookMode, CookTarget, Cooker, DerivedDataCache, PipelineSettings, DDC_DIR,
};

const USAGE: &str = "usage:
  eucalyptus-cook cook [--project DIR] [--content DIR] [--target editor|pc-client|pc-server] [--release] [--out DIR]
  eucalyptus-cook validate [--project DIR] [--content DIR] [--ship]
  eucalyptus-cook ddc-stats [--project DIR]
  eucalyptus-cook fbx-worker";

struct Args {
    project: PathBuf,
    content: Option<PathBuf>,
    target: String,
    release: bool,
    ship: bool,
    out: Option<PathBuf>,
}

fn parse(rest: &[String]) -> Result<Args, String> {
    let mut args = Args {
        project: PathBuf::from("."),
        content: None,
        target: "editor".into(),
        release: false,
        ship: false,
        out: None,
    };
    let mut it = rest.iter();
    while let Some(flag) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match flag.as_str() {
            "--project" => args.project = PathBuf::from(value()?),
            "--content" => args.content = Some(PathBuf::from(value()?)),
            "--target" => args.target = value()?,
            "--out" => args.out = Some(PathBuf::from(value()?)),
            "--release" => args.release = true,
            "--ship" => args.ship = true,
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(args)
}

fn run(command: &str, args: Args) -> Result<bool, AssetError> {
    let content = args
        .content
        .clone()
        .unwrap_or_else(|| args.project.join("content"));
    match command {
        "cook" => {
            let target = CookTarget::preset(&args.target).ok_or_else(|| {
                AssetError::Cook(format!(
                    "unknown target {}; one of {}",
                    args.target,
                    CookTarget::PRESETS.join(", ")
                ))
            })?;
            let cooker = Cooker::new(&args.project, &content)?;
            let mut db = AssetDb::open(&content, DbSettings::load(&args.project)?)?;
            let mode = if args.release {
                CookMode::Release
            } else {
                CookMode::Development
            };
            let report = cooker.cook(&mut db, &target, mode, args.out.as_deref())?;
            for line in report.lines() {
                println!("{line}");
            }
            Ok(report.errors().is_empty())
        }
        "validate" => {
            let cooker = Cooker::new(&args.project, &content)?;
            let mut db = AssetDb::open(&content, DbSettings::load(&args.project)?)?;
            cooker.register_sources(&mut db)?;
            let trigger = if args.ship {
                Trigger::PreShip
            } else {
                Trigger::PreCook
            };
            let report = db.validate_assets(trigger, None);
            for r in &report.results {
                let path = db
                    .get(r.asset)
                    .map(|rec| rec.display_path(None))
                    .unwrap_or_default();
                println!("{} {} {path}: {}", r.severity.as_str(), r.rule, r.message);
            }
            println!(
                "{} results; {}",
                report.results.len(),
                if report.blocks() { "blocked" } else { "clear" }
            );
            Ok(!report.blocks())
        }
        "ddc-stats" => {
            let settings = PipelineSettings::load(&args.project)?;
            let ddc = DerivedDataCache::open_project(&args.project, settings.ddc_max_bytes())?;
            let stats = ddc.stats();
            println!(
                "{}: {} entries, {} bytes of {} allowed",
                args.project.join(DDC_DIR).display(),
                stats.entries,
                stats.bytes,
                ddc.max_bytes()
            );
            Ok(true)
        }
        other => Err(AssetError::Cook(format!("unknown command {other}"))),
    }
}

fn main() -> ExitCode {
    let all: Vec<String> = std::env::args().skip(1).collect();
    let Some(command) = all.first().cloned() else {
        eprintln!("{USAGE}");
        return ExitCode::from(64);
    };
    if command == "fbx-worker" {
        return ExitCode::from(mer_asset_pipeline::run_fbx_worker() as u8);
    }
    if command == "--help" || command == "help" {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let args = match parse(&all[1..]) {
        Ok(args) => args,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            return ExitCode::from(64);
        }
    };
    match run(&command, args) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}
