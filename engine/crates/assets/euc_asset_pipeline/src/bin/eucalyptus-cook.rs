//! `eucalyptus-cook`: cook a project's content, check it, record where it came from, or run
//! the FBX import worker.
//!
//! ```text
//! eucalyptus-cook cook [--project DIR] [--content DIR] [--target NAME] [--release|--playtest] [--out DIR]
//! eucalyptus-cook validate [--project DIR] [--content DIR] [--ship]
//! eucalyptus-cook provenance import|check [--project DIR] [--content DIR] [--list FILE]
//! eucalyptus-cook provenance agent --role ROLE --run RUN [--task ID] --licence SPDX
//!     [--project DIR] [--content DIR] PATH...
//! eucalyptus-cook provenance credits [--project DIR] [--content DIR] [--out FILE]
//! eucalyptus-cook double-cook [--project DIR] [--content DIR] [--target T]
//! eucalyptus-cook ddc-stats [--project DIR]
//! eucalyptus-cook ddc prune --shared [--dry-run|--apply] [--max-age-days N] [--max-gb N] [--project DIR]
//! eucalyptus-cook ddc lifecycle [--project DIR]
//! eucalyptus-cook fbx-worker
//! eucalyptus-cook <other> ARGS...   runs eucalyptus-cook-<other> from beside this binary
//! ```
//!
//! A module above the pipeline adds cook commands as its own `eucalyptus-cook-<name>`
//! binary, so it needs no crate edge from here: world partition's is `eucalyptus-cook world`
//! (`euc_world_cook`, WPART-28); terrain's is `eucalyptus-cook terrain` (`euc_terrain_cook`,
//! TERR-43); lighting's is `eucalyptus-cook light` (`euc_lighting_bake`, LGT-22); tilemaps' is `eucalyptus-cook tilemap` (`euc_tilemap_cook`, TILE-18).

use std::path::PathBuf;
use std::process::ExitCode;

use euc_asset_db::{
    credits, credits_markdown, is_spdx_expression, now_unix_ms, types, AssetDb, ContentHash,
    DbSettings, ImporterMeta, Origin, ProvenanceEntry, SourceList, Trigger, CREDITS_FILE,
    SOURCE_LIST_FILE,
};
use euc_asset_pipeline::{
    importer_for, open_prunable_cache, prune, shared_lifecycle_rule, AssetError, CookMode,
    CookTarget, Cooker, DerivedDataCache, PipelineSettings, DDC_DIR,
};

const USAGE: &str = "usage:
  eucalyptus-cook cook [--project DIR] [--content DIR] [--target editor|pc-client|pc-server|web-client|web-client-etc2] [--release|--playtest] [--out DIR]
  eucalyptus-cook validate [--project DIR] [--content DIR] [--ship]
  eucalyptus-cook provenance import|check [--project DIR] [--content DIR] [--list FILE]
  eucalyptus-cook provenance agent --role ROLE --run RUN [--task ID] --licence SPDX [--project DIR] [--content DIR] PATH...
  eucalyptus-cook provenance credits [--project DIR] [--content DIR] [--out FILE]
  eucalyptus-cook double-cook [--project DIR] [--content DIR] [--target editor|pc-client|pc-server|web-client|web-client-etc2]
  eucalyptus-cook ddc-stats [--project DIR]
  eucalyptus-cook ddc prune --shared [--dry-run|--apply] [--max-age-days N] [--max-gb N] [--project DIR]
  eucalyptus-cook ddc lifecycle [--project DIR]
  eucalyptus-cook fbx-worker
  eucalyptus-cook world hlod --world FILE [--project DIR] [--content DIR] [--out DIR]
  eucalyptus-cook terrain shelter --world FILE --terrain FILE --out DIR [--project DIR] [--content DIR]
  eucalyptus-cook light bake --world DIR --bake FILE [--project DIR] [--content DIR] [--cell L/X/Y/S]... [--out DIR] [--payloads DIR | --list]
    (a world is cooked in this order: world hlod --out DIR, terrain shelter --out DIR, light bake --world DIR --list)
  eucalyptus-cook tilemap import|chunks --map PATH [--level NAME|--world NAME] [--options FILE] [--project DIR] [--content DIR] [--out FILE]
    (any other command runs eucalyptus-cook-<command> from beside this binary)

provenance import writes a ThirdParty entry into the .meta of every file in the content's
source list (assets.json by default) and checks each file's size and SHA-256 first.
provenance check exits 1 when the database and the list disagree.
provenance agent records that an agent wrote the current bytes of each PATH (content-relative).
provenance credits writes CREDITS.md (at the project root by default): every third-party asset
once, under its author, with its licence and source page.
ddc prune --shared reports what the shared cache's retention (ddc.shared_max_age_days,
ddc.shared_max_gb; the flags override them for one run) would remove from a folder share or an
s3:// bucket; it removes nothing without --apply. An HTTP cache's retention is its server's.
ddc lifecycle prints the S3 bucket lifecycle rule that expires the entries instead, the
preferred retention for a bucket.";

struct Args {
    project: PathBuf,
    content: Option<PathBuf>,
    target: String,
    release: bool,
    playtest: bool,
    ship: bool,
    out: Option<PathBuf>,
    list: Option<PathBuf>,
    role: Option<String>,
    run: Option<String>,
    task: Option<String>,
    licence: Option<String>,
    shared: bool,
    dry_run: bool,
    apply: bool,
    max_age_days: Option<u64>,
    max_gb: Option<u64>,
    paths: Vec<String>,
}

fn parse(rest: &[String]) -> Result<Args, String> {
    let mut args = Args {
        project: PathBuf::from("."),
        content: None,
        target: "editor".into(),
        release: false,
        playtest: false,
        ship: false,
        out: None,
        list: None,
        role: None,
        run: None,
        task: None,
        licence: None,
        shared: false,
        dry_run: false,
        apply: false,
        max_age_days: None,
        max_gb: None,
        paths: Vec::new(),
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
            "--list" => args.list = Some(PathBuf::from(value()?)),
            "--role" => args.role = Some(value()?),
            "--run" => args.run = Some(value()?),
            "--task" => args.task = Some(value()?),
            "--licence" => args.licence = Some(value()?),
            "--release" => args.release = true,
            "--playtest" => args.playtest = true,
            "--ship" => args.ship = true,
            "--shared" => args.shared = true,
            "--dry-run" => args.dry_run = true,
            "--apply" => args.apply = true,
            "--max-age-days" => {
                let v = value()?;
                args.max_age_days = Some(
                    v.parse()
                        .ok()
                        .filter(|d| (1..=3650).contains(d))
                        .ok_or_else(|| {
                            format!("--max-age-days {v}: a number of days, 1 to 3650")
                        })?,
                );
            }
            "--max-gb" => {
                let v = value()?;
                args.max_gb =
                    Some(v.parse().ok().filter(|g| *g <= 1_048_576).ok_or_else(|| {
                        format!("--max-gb {v}: gigabytes, 0 (no cap) to 1048576")
                    })?);
            }
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            path => args.paths.push(path.to_string()),
        }
    }
    if args.dry_run && args.apply {
        return Err("--dry-run and --apply contradict each other; give one".into());
    }
    if args.release && args.playtest {
        return Err("--release and --playtest are two different cooks; give one".into());
    }
    Ok(args)
}

/// The asset type and importer for a content path: its importer, or a plain file.
fn type_of(path: &str) -> (String, ImporterMeta) {
    match importer_for(path) {
        Some((type_id, name, version)) => (
            type_id.to_string(),
            ImporterMeta {
                name: name.into(),
                version,
                ..ImporterMeta::default()
            },
        ),
        None => (
            types::FILE.to_string(),
            ImporterMeta {
                name: "file".into(),
                version: 1,
                ..ImporterMeta::default()
            },
        ),
    }
}

fn provenance(action: &str, args: &Args, content: &std::path::Path) -> Result<bool, AssetError> {
    let mut db = AssetDb::open(content, DbSettings::load(&args.project)?)?;
    match action {
        "import" | "check" => {
            let list_path = args
                .list
                .clone()
                .unwrap_or_else(|| content.join(SOURCE_LIST_FILE));
            let list = SourceList::load(&list_path)?;
            if action == "import" {
                let import = db.import_source_list(&list, &type_of)?;
                println!(
                    "{}: {} new .meta files, {} with a new entry, {} unchanged",
                    list_path.display(),
                    import.created.len(),
                    import.appended.len(),
                    import.unchanged
                );
            }
            let problems = db.check_source_list(&list);
            for problem in &problems {
                println!("differs: {problem}");
            }
            println!(
                "{} listed files; {}",
                list.files.len(),
                if problems.is_empty() {
                    "the database agrees with the list".to_string()
                } else {
                    format!("{} differences", problems.len())
                }
            );
            Ok(problems.is_empty())
        }
        "agent" => {
            let (Some(role), Some(run), Some(licence)) = (&args.role, &args.run, &args.licence)
            else {
                return Err(AssetError::Cook(
                    "provenance agent needs --role, --run and --licence".into(),
                ));
            };
            if !is_spdx_expression(licence) {
                return Err(AssetError::Cook(format!(
                    "--licence {licence} is not an SPDX expression"
                )));
            }
            if args.paths.is_empty() {
                return Err(AssetError::Cook("give the content paths to record".into()));
            }
            let origin = Origin::Agent {
                role: role.clone(),
                run: run.clone(),
                task: args.task.clone(),
            };
            let mut planned = Vec::new();
            for path in &args.paths {
                // Only a file under the content folder is recorded: not `..`, and not a link out of
                // it (IO-14 review, S6).
                let file = euc_io::file_under(content, path)
                    .map_err(|e| AssetError::Cook(format!("{path}: {e}")))?
                    .ok_or_else(|| {
                        AssetError::Cook(format!("{path}: not a file under the content folder"))
                    })?;
                let bytes =
                    std::fs::read(file).map_err(|e| AssetError::Cook(format!("{path}: {e}")))?;
                let (type_id, importer) = type_of(path);
                let id = db.ensure_source(path, &type_id, importer)?;
                let hash = ContentHash::of(&bytes);
                let already = db
                    .get(id)
                    .and_then(|record| record.provenance.for_hash(hash))
                    .is_some_and(|entry| entry.origin == origin && &entry.licence == licence);
                if already {
                    println!("{path}: already recorded");
                } else {
                    planned.push((id, path, hash));
                }
            }
            let mut txn = db.write();
            for (id, path, hash) in &planned {
                let mut entry = ProvenanceEntry::new(*hash, origin.clone(), licence.clone());
                entry.at_unix_ms = now_unix_ms();
                txn.append_provenance(*id, entry);
                println!("{path}: agent {role}, run {run}, {licence}");
            }
            txn.commit()?;
            println!("{} entries recorded", planned.len());
            Ok(true)
        }
        "credits" => {
            let game = args
                .project
                .canonicalize()
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "This game".into());
            let list = credits(&db);
            let out = args
                .out
                .clone()
                .unwrap_or_else(|| args.project.join(CREDITS_FILE));
            euc_asset_db::write_atomic(&out, credits_markdown(&game, &list).as_bytes())?;
            println!("{}: {} third-party assets", out.display(), list.len());
            Ok(true)
        }
        other => Err(AssetError::Cook(format!(
            "unknown provenance action {other}; one of import, check, agent, credits"
        ))),
    }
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
            } else if args.playtest {
                CookMode::Playtest
            } else {
                CookMode::Development
            };
            let report = cooker.cook(&mut db, &target, mode, args.out.as_deref())?;
            for line in report.lines() {
                println!("{line}");
            }
            Ok(report.errors().is_empty())
        }
        "provenance" => {
            let Some(action) = args.paths.first().cloned() else {
                return Err(AssetError::Cook(
                    "provenance needs an action: import, check, agent or credits".into(),
                ));
            };
            let mut args = args;
            args.paths.remove(0);
            provenance(&action, &args, &content)
        }
        "validate" => {
            let cooker = Cooker::new(&args.project, &content)?;
            let mut db = AssetDb::open(&content, DbSettings::load(&args.project)?)?;
            let unread = cooker.register_sources(&mut db)?.unread;
            for line in &unread {
                println!("error {line}");
            }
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
            let blocked = report.blocks() || !unread.is_empty();
            println!(
                "{} results; {}",
                report.results.len(),
                if blocked { "blocked" } else { "clear" }
            );
            Ok(!blocked)
        }
        "double-cook" => {
            // The determinism job: every source twice past the cache, on one thread and then
            // across the workers. A mismatch fails the command.
            let target = CookTarget::preset(&args.target).ok_or_else(|| {
                AssetError::Cook(format!(
                    "unknown target {}; one of {}",
                    args.target,
                    CookTarget::PRESETS.join(", ")
                ))
            })?;
            let cooker = Cooker::new(&args.project, &content)?;
            let mut db = AssetDb::open(&content, DbSettings::load(&args.project)?)?;
            let report = cooker.double_cook(&mut db, &target)?;
            for line in report.lines() {
                println!("{line}");
            }
            Ok(report.ok())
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
            if settings.ddc_shared_url.is_empty() {
                println!("shared cache: none (ddc.shared_url is empty)");
            } else {
                // Never a password someone wrote into the address (APIPE-44).
                println!(
                    "shared cache: {} ({})",
                    euc_asset_pipeline::ddc::redact_address(&settings.ddc_shared_url),
                    if settings.ddc_shared_write {
                        "read and write"
                    } else {
                        "read only"
                    }
                );
            }
            Ok(true)
        }
        "ddc" => ddc(&args),
        other => Err(AssetError::Cook(format!("unknown command {other}"))),
    }
}

/// `ddc prune --shared` and `ddc lifecycle` (APIPE-42). A prune is a dry run unless `--apply`
/// is given; nothing else in the engine prunes a shared cache.
fn ddc(args: &Args) -> Result<bool, AssetError> {
    let mut settings = PipelineSettings::load(&args.project)?;
    if let Some(days) = args.max_age_days {
        settings.ddc_shared_max_age_days = days;
    }
    if let Some(gb) = args.max_gb {
        settings.ddc_shared_max_gb = gb;
    }
    match args.paths.first().map(String::as_str) {
        Some("prune") => {
            if !args.shared {
                return Err(AssetError::Cook(
                    "ddc prune removes from the shared cache: pass --shared (the local cache \
                     trims itself to ddc.local_max_gb as it cooks)"
                        .into(),
                ));
            }
            let cache = open_prunable_cache(&settings, &args.project, args.apply)?;
            // Ages are measured from now, which is wall-clock by nature.
            #[allow(clippy::disallowed_methods)]
            let now = std::time::SystemTime::now();
            let report = prune(cache.as_ref(), &settings.ddc_retention(), now, args.apply)?;
            println!(
                "retention: unused for {} days{}",
                settings.ddc_shared_max_age_days,
                match settings.ddc_shared_max_gb {
                    0 => String::new(),
                    gb => format!(", at most {gb} GB"),
                }
            );
            for line in report.lines() {
                println!("{line}");
            }
            Ok(report.failed == 0)
        }
        Some("lifecycle") => {
            print!("{}", shared_lifecycle_rule(&settings)?);
            eprintln!(
                "apply with: aws s3api put-bucket-lifecycle-configuration --bucket BUCKET \
                 --lifecycle-configuration file://rule.json (it replaces the bucket's whole \
                 lifecycle configuration: merge it into any rules the bucket has)"
            );
            Ok(true)
        }
        Some(other) => Err(AssetError::Cook(format!(
            "unknown ddc action {other}; prune or lifecycle"
        ))),
        None => Err(AssetError::Cook(
            "ddc needs an action: prune or lifecycle".into(),
        )),
    }
}

/// The commands this binary runs itself.
const BUILT_IN: [&str; 7] = [
    "cook",
    "validate",
    "provenance",
    "double-cook",
    "ddc-stats",
    "ddc",
    "fbx-worker",
];

/// Runs `command` as the binary `eucalyptus-cook-<command>` beside this one, with `rest`,
/// and gives its exit code; `None` when there is no such binary.
fn external(command: &str, rest: &[String]) -> Option<ExitCode> {
    let named = !command.is_empty()
        && !command.starts_with('-')
        && command
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !named {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let path = exe.with_file_name(format!(
        "eucalyptus-cook-{command}{}",
        std::env::consts::EXE_SUFFIX
    ));
    if !path.is_file() {
        return None;
    }
    match std::process::Command::new(&path).args(rest).status() {
        Ok(status) => Some(ExitCode::from(
            status.code().map_or(1, |code| code.clamp(0, 255) as u8),
        )),
        Err(e) => {
            eprintln!("{}: {e}", path.display());
            Some(ExitCode::from(1))
        }
    }
}

fn main() -> ExitCode {
    let all: Vec<String> = std::env::args().skip(1).collect();
    let Some(command) = all.first().cloned() else {
        eprintln!("{USAGE}");
        return ExitCode::from(64);
    };
    if command == "fbx-worker" {
        return ExitCode::from(euc_asset_pipeline::run_fbx_worker() as u8);
    }
    if command == "--help" || command == "help" {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if !BUILT_IN.contains(&command.as_str())
        && let Some(code) = external(&command, &all[1..])
    {
        return code;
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
