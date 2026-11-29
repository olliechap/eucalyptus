//! Gates: what must pass for a change, as data in `verify/gates/*.ron`.
//!
//! Gate files are a protected path (`agents/protected-areas.ron`): changing one needs a person.
//! A file holds a list of gates:
//!
//! ```ron
//! [
//!     (
//!         id: "gate.unit",
//!         kind: Unit,
//!         scope: (crates: ["*"]),
//!         triggers: [SelfCheck, PreMerge, MergeQueue, Nightly],
//!         owner: "qa-lead",
//!         timeout_s: 3600,
//!         run: Cargo(["test", "{crates}", "--no-fail-fast"]),
//!     ),
//! ]
//! ```

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::graph::CrateGraph;
use crate::VerifyError;

/// Where gate files live, relative to the project root.
pub const GATES_DIR: &str = "verify/gates";
/// The argument placeholder for a gate's screenshot folder.
pub const SHOTS_ARG: &str = "{shots}";

/// A gate's id: `gate.unit`, `gate.golden.rooftop_run`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GateId(pub String);

impl GateId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for GateId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a gate checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum GateKind {
    Build,
    Lint,
    Unit,
    Property,
    Concurrency,
    Miri,
    Golden,
    Determinism,
    Perf,
    Scenario,
    Bot,
    NetSoak,
    Soak,
    Fuzz,
    Visual,
    SurfaceContract,
    DocFreshness,
    Mutation,
}

/// When a suite runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Trigger {
    /// Inside an agent's workspace, before it hands work in.
    SelfCheck,
    PreMerge,
    MergeQueue,
    Nightly,
    Weekly,
    Release,
}

impl Trigger {
    pub const ALL: [Trigger; 6] = [
        Trigger::SelfCheck,
        Trigger::PreMerge,
        Trigger::MergeQueue,
        Trigger::Nightly,
        Trigger::Weekly,
        Trigger::Release,
    ];

    /// The command-line name: `pre-merge`.
    pub fn as_str(self) -> &'static str {
        match self {
            Trigger::SelfCheck => "self-check",
            Trigger::PreMerge => "pre-merge",
            Trigger::MergeQueue => "merge-queue",
            Trigger::Nightly => "nightly",
            Trigger::Weekly => "weekly",
            Trigger::Release => "release",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|trigger| trigger.as_str() == name)
    }
}

/// The crates and paths that make a gate relevant to a change.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PathSet {
    /// Selected for every change at its triggers.
    pub always: bool,
    /// Crates by package name; `"*"` is every workspace crate.
    pub crates: Vec<String>,
    /// Globs relative to the project root: `*` stays inside a folder, `**` crosses folders.
    pub paths: Vec<String>,
}

impl PathSet {
    /// True when the gate covers `krate`.
    pub fn covers_crate(&self, krate: &str) -> bool {
        self.crates.iter().any(|name| name == "*" || name == krate)
    }

    /// The first glob that matches `path`.
    pub fn matching_path(&self, path: &str) -> Option<&str> {
        self.paths
            .iter()
            .find(|glob| glob_match(glob, path))
            .map(String::as_str)
    }
}

/// How a failing gate is retried, and whether repeat flakes are quarantined.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FlakePolicy {
    /// Reruns after a failure. `None` uses `verify.flake_retries`.
    pub retries: Option<u32>,
    /// A gate that keeps flaking (`verify.quarantine_after` flakes within
    /// `verify.quarantine_window_days` on the main line) is quarantined with a follow-up task
    /// ([`crate::quarantine`]). It still runs, and a hard failure still fails.
    pub quarantine: bool,
}

/// What the runner executes for a gate. Commands run from the engine folder.
///
/// In any argument, `{shots}` becomes the folder the run keeps the gate's screenshots in
/// (`<run>/<gate>.shots`), for gates with [`Gate::shots`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GateRun {
    /// `cargo` with these arguments. `{crates}` becomes one `-p <crate>` per impacted crate in
    /// the gate's scope, or `--workspace` when the whole workspace is in play.
    Cargo(Vec<String>),
    /// Any program with arguments.
    Exec { program: String, args: Vec<String> },
    /// Results come from somewhere else, such as a CI step; the runner reports it skipped.
    External,
}

/// Image goldens a gate's screenshots are compared with, once its command passes.
///
/// Every PNG the command writes into `{shots}` (or those named by `only`) is one golden: the
/// key is `(test, file stem, platform, GPU class, config)`, with the platform and GPU class of
/// the machine that ran it. A screenshot with no approved golden fails, so a new or changed
/// shot reaches a person as a proposal (`euc-verify golden propose-shots`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShotGoldens {
    /// The golden test: `rooftop_run.tier1`.
    pub test: String,
    /// The build-configuration part of the key: `debug-640x360`.
    pub config: String,
    /// Compare only screenshots whose names start with one of these; empty compares every one.
    #[serde(default)]
    pub only: Vec<String>,
    /// Screenshots that must be there; a missing one fails the gate.
    #[serde(default)]
    pub expect: Vec<String>,
}

impl ShotGoldens {
    /// Whether the screenshot `name` (a file stem) is compared.
    pub fn compares(&self, name: &str) -> bool {
        self.only.is_empty()
            || self
                .only
                .iter()
                .any(|prefix| name.starts_with(prefix.as_str()))
    }
}

/// One gate, as data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gate {
    pub id: GateId,
    pub kind: GateKind,
    pub scope: PathSet,
    pub triggers: Vec<Trigger>,
    /// Kind-specific limits by name, such as `image_mean_max`. Protected like the file.
    #[serde(default)]
    pub thresholds: BTreeMap<String, f64>,
    /// The role or person who owns the gate.
    pub owner: String,
    /// Wall time for one attempt, in seconds.
    pub timeout_s: u64,
    #[serde(default)]
    pub flake_policy: FlakePolicy,
    /// The gate runs hidden variants of its kind's families when the gate host configures a
    /// store and a signed policy (VER-38, [`crate::hidden`]). Without the flag, the gate's
    /// process never gets the store's variables.
    #[serde(default)]
    pub hidden_variants: bool,
    pub run: GateRun,
    /// Image goldens its screenshots are compared with. Thresholds `image_mean_max` and
    /// `image_p99_max` override the project's for this gate.
    #[serde(default)]
    pub shots: Option<ShotGoldens>,
    /// The file it was read from, relative to the project root.
    #[serde(skip)]
    pub source: Option<String>,
}

impl Gate {
    pub fn timeout(&self) -> Duration {
        Duration::from_secs(self.timeout_s)
    }

    pub fn runs_at(&self, trigger: Trigger) -> bool {
        self.triggers.contains(&trigger)
    }
}

/// Every gate, with the crate graph that suite selection walks.
#[derive(Clone, Debug, Default)]
pub struct GateRegistry {
    gates: Vec<Gate>,
    crates: CrateGraph,
}

impl GateRegistry {
    /// Gates sorted by id. Two gates with one id are an error.
    pub fn new(mut gates: Vec<Gate>, crates: CrateGraph) -> Result<Self, VerifyError> {
        gates.sort_by(|a, b| a.id.cmp(&b.id));
        if let Some(pair) = gates.windows(2).find(|pair| pair[0].id == pair[1].id) {
            return Err(VerifyError::parse(
                pair[1].source.as_deref().unwrap_or(GATES_DIR),
                format!("gate {} is defined twice", pair[1].id),
            ));
        }
        Ok(Self { gates, crates })
    }

    /// The gate files in the working tree and the workspace's crate graph.
    pub fn load(project_root: &Path) -> Result<Self, VerifyError> {
        let gates = load_gates(project_root)?;
        Self::new(gates, CrateGraph::load(project_root)?)
    }

    /// The gate files as they are at `base` (a git revision), plus gates only the working tree
    /// adds. A change cannot delete or weaken a gate that judges it: where both define a gate,
    /// the base definition wins.
    pub fn load_with_base(project_root: &Path, base: &str) -> Result<Self, VerifyError> {
        let head = load_gates(project_root)?;
        let base = load_gates_at(project_root, base)?;
        Self::new(merge_base(base, head), CrateGraph::load(project_root)?)
    }

    pub fn gates(&self) -> &[Gate] {
        &self.gates
    }

    pub fn get(&self, id: &GateId) -> Result<&Gate, VerifyError> {
        self.gates
            .iter()
            .find(|gate| &gate.id == id)
            .ok_or_else(|| VerifyError::UnknownGate(id.clone()))
    }

    pub fn crates(&self) -> &CrateGraph {
        &self.crates
    }
}

/// Base gates, then head gates whose ids the base does not have.
pub fn merge_base(base: Vec<Gate>, head: Vec<Gate>) -> Vec<Gate> {
    let mut out = base;
    for gate in head {
        if !out.iter().any(|kept| kept.id == gate.id) {
            out.push(gate);
        }
    }
    out
}

/// Every gate in `<root>/verify/gates/*.ron`. A missing folder is no gates.
pub fn load_gates(project_root: &Path) -> Result<Vec<Gate>, VerifyError> {
    let dir = project_root.join(GATES_DIR);
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(VerifyError::io(&dir, err)),
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("ron"))
        .collect();
    files.sort();
    let mut gates = Vec::new();
    for file in files {
        let text = fs::read_to_string(&file).map_err(|err| VerifyError::io(&file, err))?;
        let relative = format!(
            "{GATES_DIR}/{}",
            file.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
        );
        gates.extend(parse_gates(&relative, &text)?);
    }
    Ok(gates)
}

/// The gate files at a git revision. A revision without the folder has no gates.
pub fn load_gates_at(project_root: &Path, revision: &str) -> Result<Vec<Gate>, VerifyError> {
    let Ok(listing) = git(
        project_root,
        &["ls-tree", "--name-only", &format!("{revision}:{GATES_DIR}")],
    ) else {
        return Ok(Vec::new());
    };
    let mut gates = Vec::new();
    for name in listing.lines().filter(|name| name.ends_with(".ron")) {
        let path = format!("{GATES_DIR}/{name}");
        let text = git(project_root, &["show", &format!("{revision}:{path}")])?;
        gates.extend(parse_gates(&path, &text)?);
    }
    Ok(gates)
}

/// Parses one gate file. `source` is its path relative to the project root.
pub fn parse_gates(source: &str, text: &str) -> Result<Vec<Gate>, VerifyError> {
    let mut gates: Vec<Gate> =
        ron::from_str(text).map_err(|err| VerifyError::parse(source, err))?;
    for gate in &mut gates {
        if gate.triggers.is_empty() {
            return Err(VerifyError::parse(
                source,
                format!("gate {} runs at no trigger", gate.id),
            ));
        }
        let args: &[String] = match &gate.run {
            GateRun::Cargo(args) | GateRun::Exec { args, .. } => args,
            GateRun::External => &[],
        };
        let names_shots = args.iter().any(|arg| arg.contains(SHOTS_ARG));
        match &gate.shots {
            Some(shots) => {
                if !names_shots {
                    return Err(VerifyError::parse(
                        source,
                        format!(
                            "gate {} has shots but its command never names {SHOTS_ARG}",
                            gate.id
                        ),
                    ));
                }
                crate::golden::GoldenKey::new(&shots.test, "v", "p", None, &shots.config)
                    .validate()
                    .map_err(|err| {
                        VerifyError::parse(source, format!("gate {}: {err}", gate.id))
                    })?;
            }
            None if names_shots => {
                return Err(VerifyError::parse(
                    source,
                    format!("gate {} names {SHOTS_ARG} but has no shots", gate.id),
                ));
            }
            None => {}
        }
        gate.source = Some(source.to_string());
    }
    Ok(gates)
}

pub(crate) fn git(project_root: &Path, args: &[&str]) -> Result<String, VerifyError> {
    let output = Command::new("git")
        .arg("-C")
        .arg(project_root)
        .args(args)
        .output()
        .map_err(|err| VerifyError::tool("git", err))?;
    if !output.status.success() {
        return Err(VerifyError::tool(
            "git",
            String::from_utf8_lossy(&output.stderr).trim(),
        ));
    }
    String::from_utf8(output.stdout).map_err(|err| VerifyError::tool("git", err))
}

/// Matches `path` against a glob: `*` and `?` stay inside one folder, `**` spans folders, and a
/// pattern without wildcards also matches everything under it.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let pattern = pattern.trim_end_matches('/');
    if !pattern.contains(['*', '?']) {
        return path == pattern
            || path
                .strip_prefix(pattern)
                .is_some_and(|rest| rest.starts_with('/'));
    }
    let parts: Vec<&str> = pattern.split('/').collect();
    let segments: Vec<&str> = path.split('/').collect();
    match_segments(&parts, &segments)
}

fn match_segments(parts: &[&str], segments: &[&str]) -> bool {
    match parts.split_first() {
        None => segments.is_empty(),
        Some((&"**", rest)) => {
            (0..=segments.len()).any(|skip| match_segments(rest, &segments[skip..]))
        }
        Some((part, rest)) => match segments.split_first() {
            Some((segment, tail)) => match_segment(part, segment) && match_segments(rest, tail),
            None => false,
        },
    }
}

/// One path segment against a pattern with `*` and `?`.
fn match_segment(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0, 0);
    // The last `*` seen and the text position it was tried at, to backtrack to.
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs_match_folders_and_wildcards() {
        assert!(glob_match("docs", "docs/a/b.md"));
        assert!(glob_match("docs/", "docs/a.md"));
        assert!(!glob_match("docs", "docsx/a.md"));
        assert!(glob_match("docs/**/*.md", "docs/a/b/c.md"));
        assert!(glob_match("docs/**/*.md", "docs/c.md"));
        assert!(!glob_match("docs/*.md", "docs/a/c.md"));
        assert!(glob_match(
            "engine/crates/*/euc_rhi*/**",
            "engine/crates/rendering/euc_rhi/src/lib.rs"
        ));
        assert!(glob_match("a?c", "abc"));
        assert!(!glob_match("a?c", "abbc"));
    }

    #[test]
    fn gate_files_parse_and_name_their_source() {
        let text = r#"[
            (
                id: "gate.unit",
                kind: Unit,
                scope: (crates: ["*"]),
                triggers: [PreMerge],
                owner: "qa-lead",
                timeout_s: 60,
                run: Cargo(["test", "{crates}"]),
            ),
        ]"#;
        let gates = parse_gates("verify/gates/x.ron", text).unwrap();
        assert_eq!(gates[0].id, GateId::new("gate.unit"));
        assert_eq!(gates[0].source.as_deref(), Some("verify/gates/x.ron"));
        assert!(gates[0].scope.covers_crate("euc_ecs"));
        let bad = parse_gates("verify/gates/y.ron", "[(id: \"g\")]").unwrap_err();
        assert!(bad.to_string().starts_with("verify/gates/y.ron:"), "{bad}");
    }

    #[test]
    fn the_projects_gate_files_parse() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let gates = load_gates(&root).unwrap();
        assert!(gates.iter().any(|gate| gate.id.as_str() == "gate.unit"));
        GateRegistry::new(gates, CrateGraph::default()).unwrap();
    }
}
