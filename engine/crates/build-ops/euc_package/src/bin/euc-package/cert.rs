//! `euc-package cert`: the release checklists and the report on one build (PKG-07).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use euc_package::cert::{
    gate_ids, people, ron_files, CertBuild, CertKind, CertPlatform, CertReport, Checklist,
    GateEvidence, SignOff, CERT_DIR,
};
use euc_package::PublicKey;

use super::Args;

const USAGE: &str = "\
Usage: euc-package cert check [--checklist <file>]... [--project <dir>]
       euc-package cert report --platform pc|dedicated-server|web --package <path>
                               --commit <sha> --gates <report.json>... --out <dir>
                               [--trust <key.pub>]... [--signoffs <file>]
                               [--checklist <file>]... [--project <dir>]

check reads the checklists in cert/ and checks each row against verify/gates.
report says whether one built package is ready to release.
  --package <path>     pc: the install folder or .zip; dedicated-server: the OCI layout folder;
                       web: the release folder
  --commit <sha>       the engine commit the package was built from, 40 hex digits
  --gates <file>       an euc-verify report.json of that commit; repeat for more
  --out <dir>          where cert-report.json and cert-report.md go
  --trust <key.pub>    pc: the release key the package is signed with; repeat for more
  --signoffs <file>    the sign-offs and waivers for this build, which only a person writes
  --checklist <file>   more rows, added to cert/'s
  --project <dir>      the project (default: found from here)
Exit codes: 0 ready, 1 blocked or refused, 2 usage.";

/// Why a command ended without a result.
enum Stop {
    /// The command line is wrong.
    Usage(String),
    /// Something was refused.
    Refused(String),
}

impl From<euc_package::PackageError> for Stop {
    fn from(err: euc_package::PackageError) -> Self {
        Self::Refused(err.to_string())
    }
}

pub(crate) fn run(args: &Args) -> ExitCode {
    let command: Vec<&str> = args.positional.iter().map(String::as_str).collect();
    let result = match command[..] {
        ["check"] => check(args),
        ["report"] => report(args),
        ["help"] => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        _ => Err(Stop::Usage(
            "cert takes one command, check or report, and options".into(),
        )),
    };
    match result {
        Ok(code) => code,
        Err(Stop::Usage(err)) => {
            eprintln!("error: {err}\n\n{USAGE}");
            ExitCode::from(2)
        }
        Err(Stop::Refused(err)) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn check(args: &Args) -> Result<ExitCode, Stop> {
    args.check_known(&["checklist", "project"])
        .map_err(Stop::Usage)?;
    let project = project(args)?;
    let gates = gate_ids(&project)?;
    let own = project.join(CERT_DIR);
    let mut paths = ron_files(&own)?;
    paths.extend(args.all("checklist").into_iter().map(PathBuf::from));
    let (mut rows, mut auto) = (0, 0);
    let mut problems = Vec::new();
    for path in &paths {
        let checked = Checklist::load(path, &project)
            .and_then(|(list, _)| list.check(&gates).map(|()| list))
            .map_err(|err| err.to_string())
            .and_then(|list| {
                // `report` reads one file of cert/, by its platform's name; it would leave the
                // rows of any other out without a word.
                let read = own_file(list.platform);
                if path.parent() == Some(&own) && *path != own.join(&read) {
                    return Err(format!("a report reads {read}, never this file"));
                }
                Ok(list)
            });
        match checked {
            Ok(list) => {
                let n = auto_rows(&list);
                println!(
                    "{}: {}, {} rows ({n} Auto, {} Manual)",
                    path.display(),
                    list.platform.as_str(),
                    list.items.len(),
                    list.items.len() - n
                );
                rows += list.items.len();
                auto += n;
            }
            Err(err) => problems.push(format!("{}:\n{err}", path.display())),
        }
    }
    if !problems.is_empty() {
        return Err(Stop::Refused(problems.join("\n")));
    }
    println!(
        "cert ok: {} checklists, {rows} rows ({auto} Auto, {} Manual)",
        paths.len(),
        rows - auto
    );
    Ok(ExitCode::SUCCESS)
}

/// The name of a platform's checklist in cert/.
fn own_file(platform: CertPlatform) -> String {
    format!("{}.ron", platform.as_str())
}

fn auto_rows(list: &Checklist) -> usize {
    list.items
        .iter()
        .filter(|item| matches!(item.kind, CertKind::Auto { .. }))
        .count()
}

fn report(args: &Args) -> Result<ExitCode, Stop> {
    args.check_known(&[
        "platform",
        "package",
        "commit",
        "gates",
        "out",
        "trust",
        "signoffs",
        "checklist",
        "project",
    ])
    .map_err(Stop::Usage)?;
    let require = |name: &str| args.require(name).map_err(Stop::Usage);
    let platform = require("platform")?;
    let platform = CertPlatform::parse(platform)
        .ok_or_else(|| Stop::Usage(format!("unknown platform {platform:?}")))?;
    let package = PathBuf::from(require("package")?);
    let commit = require("commit")?;
    require("gates")?;
    let out = PathBuf::from(require("out")?);
    let trust = args.all("trust");
    if (platform == CertPlatform::Pc) == trust.is_empty() {
        return Err(Stop::Usage(
            "--trust names the key a pc package is signed with: pc needs it, and the other \
             platforms are not signed"
                .into(),
        ));
    }
    let trusted = trust
        .into_iter()
        .map(|path| PublicKey::load(Path::new(path)))
        .collect::<Result<Vec<_>, _>>()?;
    let project = project(args)?;

    let build = CertBuild::open(platform, &package, &trusted, commit)?;
    let mut confidential = false;
    let mut checklists = Vec::new();
    let own = project.join(CERT_DIR).join(own_file(platform));
    for path in std::iter::once(own).chain(args.all("checklist").into_iter().map(PathBuf::from)) {
        let (list, outside) = Checklist::load(&path, &project)?;
        confidential |= outside;
        checklists.push(list);
    }
    let evidence = args
        .all("gates")
        .into_iter()
        .map(|path| {
            let path = Path::new(path);
            let bytes = std::fs::read(path)
                .map_err(|err| Stop::Refused(format!("{}: {err}", path.display())))?;
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            Ok(GateEvidence::read(&name, &bytes, commit)?)
        })
        .collect::<Result<Vec<_>, Stop>>()?;
    let signoffs = match args.path("signoffs") {
        Some(path) => SignOff::load(&path)?,
        None => Vec::new(),
    };
    let report = CertReport::evaluate(
        build,
        &checklists,
        confidential,
        &gate_ids(&project)?,
        &evidence,
        &signoffs,
        &people(&project)?,
    )?;
    report.write(&out, &project)?;
    println!("wrote the report to {}", out.display());
    let ready = report.require_ready();
    if let Err(err) = &ready {
        eprintln!("{err}");
    }
    println!("{}", report.summary());
    Ok(if ready.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// `--project`, or the nearest folder above here with verification gates.
fn project(args: &Args) -> Result<PathBuf, Stop> {
    if let Some(path) = args.path("project") {
        return Ok(path);
    }
    let here = std::env::current_dir().map_err(|err| Stop::Refused(err.to_string()))?;
    here.ancestors()
        .find(|dir| dir.join("verify/gates").is_dir())
        .map(Path::to_path_buf)
        .ok_or_else(|| Stop::Usage("no project above this folder; pass --project".into()))
}
