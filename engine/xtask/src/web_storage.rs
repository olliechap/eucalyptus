//! `xtask web-storage` (VER-42): no new pipeline over WebGPU's 8 storage buffers per stage.
//!
//! WebGPU guarantees 8 storage buffers per shader stage, and the RHI-35 audit found 87 pipelines
//! over it; REND-48's recount left 6, all geometry culls (GEOM-28). This step keeps the number
//! from growing while the fixes land. Its tests run with the WebGPU profile on
//! (`EUC_RHI_WEB_PROFILE=1`) and pipelines' storage buffers counted (`EUC_RHI_WEB_STORAGE_COUNT`,
//! which also lifts the wgpu device's limit, so every pipeline compiles, while the caps the engine
//! reads keep a page's 8 and it makes a page's choices): euc_rhi writes one line for each new
//! pipeline, with its label, a signature of its layouts and its storage buffers per stage. The
//! step fails on a pipeline over 8 in a stage that the allow-list (`ci/web-storage-allow.ron`)
//! does not name, or a listed one whose count in a stage rose; one that shrank or left is
//! printed.
//!
//! Which tests run (`reviews/p4w-ver42-budget-ruling.md`):
//! - `xtask web-storage --full` runs every test of the 19 crates that make a renderer, one
//!   process a test, and logs the pipelines each one creates. From that it picks the cheapest
//!   tests that together create every (label, signature) pair, and checks that
//!   `ci/web-storage-targets.ron` still covers them: if it does not, it fails and prints the
//!   new cover. About 45 minutes; required at each rendering done-sweep and before VER-32.
//! - `xtask web-storage`, the pre-merge step, runs only the tests in
//!   `ci/web-storage-targets.ron`, about 10 minutes.
//! - `--native` runs either without the profile, for the profile-only comparison.
//!
//! Both read the test binaries `cargo test --workspace` builds, so after ci's test step nothing
//! compiles. First the step checks the source (`scan`, `reviews/p4w-pr914-review.md`):
//! - K2: test code in those crates makes its devices through `euc_rhi`'s test constructors,
//!   which alone take the profile;
//! - N1: no other code calls those constructors;
//! - G1: every crate with a normal dependency on `euc_renderer` whose tests make a device is one
//!   of [`CRATES`] or exempt in the targets file;
//! - G2: every `impl RenderFeature` of those crates is in the targets file's feature list,
//!   which `--full` writes.
//!
//! The allow-list, the targets file and the step in `pre-merge.ron` are qa-lead paths.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;

mod scan;

/// The crates whose tests make a renderer: the RHI-35 audit's 16, and the three G1 found
/// (reviews/p4w-pr914-review.md C3): `euc_client`, whose `page_ready` test makes the client's 3D
/// feature set on a page, `euc_settings`, whose probe test times a render pass on a device, and
/// `euc_engine_mcp`, whose capture tests draw.
pub const CRATES: &[&str] = &[
    "euc_renderer",
    "euc_renderer_vt",
    "euc_geometry",
    "euc_materials",
    "euc_lighting",
    "euc_env_render",
    "euc_env_water",
    "euc_post",
    "euc_vfx",
    "euc_vfx_canvas",
    "euc_char_render",
    "euc_terrain_render",
    "euc_world_render",
    "euc_voxel",
    "euc_iso",
    "euc_ui",
    "euc_client",
    "euc_settings",
    "euc_engine_mcp",
];

/// The allow-list, from the workspace root (`engine/`).
pub const ALLOW_LIST: &str = "ci/web-storage-allow.ron";
/// The tests the pre-merge step runs, derived by `--full`.
pub const TARGETS: &str = "ci/web-storage-targets.ron";

/// `euc_rhi::WEB_PROFILE_VAR`.
const WEB_PROFILE_VAR: &str = "EUC_RHI_WEB_PROFILE";
/// `euc_rhi::WEB_STORAGE_COUNT_VAR`.
const WEB_STORAGE_COUNT_VAR: &str = "EUC_RHI_WEB_STORAGE_COUNT";
/// The storage buffers per stage the profile is lifted to, as the audit's pass 4 did.
const LIFTED: u32 = 32;
/// WebGPU's guaranteed storage buffers per stage (`euc_rhi::WEBGPU_STORAGE_PER_STAGE`).
const WEBGPU_LIMIT: u32 = 8;
/// `euc_rhi::STORAGE_COUNT_LINE`: what a counting device writes for each new pipeline.
const COUNT_LINE: &str = "euc_rhi pipeline storage:";
/// The adapter line a test device writes once, and what it says when counting.
const ADAPTER_LINE: &str = "GPU tests run on adapter";
const COUNTING_NOTE: &str = "storage buffers counted";
const PROFILE_NOTE: &str = "with WebGPU's features";

/// The pre-merge step's time budget: 10 minutes on the 4-core ci container, warm, on llvmpipe.
/// Going over prints a warning and never fails the step; the change that pushed it over trims
/// the subset (`reviews/p4w-ver42-budget-ruling.md`).
pub const BUDGET: Duration = Duration::from_secs(10 * 60);
/// A test slower than this is left out of the cover unless it alone creates a pipeline.
pub const SLOW: Duration = Duration::from_secs(60);
/// Test processes run at once.
/// Half the cores, from 1 to 4: llvmpipe runs threads of its own (N2). 2 on the 4-core ci
/// container.
fn jobs() -> usize {
    std::thread::available_parallelism()
        .map_or(2, |n| n.get() / 2)
        .clamp(1, 4)
}

/// REND-48's recount (`ci-logs/p4w/rend48-recount-counts.log`): the allow-list may shrink below
/// this, never grow past it (`the_allow_list_never_grows`).
#[cfg(test)]
const RECOUNT: &[(&str, [u32; 3])] = &[
    ("geometry.cull", [3, 3, 10]),
    ("geometry.cull.vis", [3, 3, 13]),
    ("geometry.cull_late", [3, 3, 10]),
    ("geometry.cull_late.vis", [3, 3, 13]),
    ("geometry.meshlet_cull", [3, 3, 9]),
    ("geometry.vis_late_begin", [3, 3, 13]),
];

/// Storage buffers in each stage: vertex, fragment, compute.
pub type Counts = [u32; 3];
/// A pipeline as the count tells pipelines apart: its label and its layouts' signature.
pub type Pair = (String, String);

// ---------- The allow-list ----------

/// One allow-list entry.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Allowed {
    pub pipeline: String,
    pub vertex: u32,
    pub fragment: u32,
    pub compute: u32,
}

/// Reads the allow-list: pipelines by label, each at most once.
pub fn parse_allow_list(text: &str) -> Result<BTreeMap<String, Counts>, String> {
    let entries: Vec<Allowed> =
        ron::from_str(text).map_err(|err| format!("{ALLOW_LIST}: {err}"))?;
    let mut list = BTreeMap::new();
    for entry in entries {
        let counts = [entry.vertex, entry.fragment, entry.compute];
        if list.insert(entry.pipeline.clone(), counts).is_some() {
            return Err(format!("{ALLOW_LIST}: {} is listed twice", entry.pipeline));
        }
    }
    Ok(list)
}

// ---------- The log ----------

/// One logged pipeline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Logged {
    pub label: String,
    pub signature: String,
    pub counts: Counts,
    /// The harness's thread name, `-` when another thread made it.
    pub thread: String,
}

/// Reads a [`COUNT_LINE`]: the fields after the label read from the end.
pub fn parse_line(line: &str) -> Option<Logged> {
    let rest = &line[line.find(COUNT_LINE)? + COUNT_LINE.len()..];
    let words: Vec<&str> = rest.split_whitespace().collect();
    if words.len() < 6 {
        return None;
    }
    let (label, fields) = words.split_at(words.len() - 5);
    let field = |at: usize, key: &str| fields[at].strip_prefix(key).map(str::to_string);
    let count = |at: usize, key: &str| field(at, key)?.parse::<u32>().ok();
    Some(Logged {
        label: label.join(" "),
        signature: field(0, "sig=")?,
        counts: [
            count(1, "vertex=")?,
            count(2, "fragment=")?,
            count(3, "compute=")?,
        ],
        thread: field(4, "test=")?,
    })
}

/// Every pair in `logged`, each with the most storage buffers it was seen with in each stage.
pub fn pairs<'a>(logged: impl IntoIterator<Item = &'a Logged>) -> BTreeMap<Pair, Counts> {
    let mut found: BTreeMap<Pair, Counts> = BTreeMap::new();
    for line in logged {
        let entry = found
            .entry((line.label.clone(), line.signature.clone()))
            .or_default();
        for (have, new) in entry.iter_mut().zip(line.counts) {
            *have = (*have).max(new);
        }
    }
    found
}

/// The pipelines over WebGPU's 8 in a stage, by label (signatures of one label merged, most in
/// each stage), as the allow-list names them.
pub fn over_limit(found: &BTreeMap<Pair, Counts>) -> BTreeMap<String, Counts> {
    let mut over: BTreeMap<String, Counts> = BTreeMap::new();
    for ((label, _), counts) in found {
        if counts.iter().any(|count| *count > WEBGPU_LIMIT) {
            let entry = over.entry(label.clone()).or_default();
            for (have, new) in entry.iter_mut().zip(counts) {
                *have = (*have).max(*new);
            }
        }
    }
    over
}

// ---------- Comparing with the allow-list ----------

/// What a run found against the allow-list.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Over 8 and not listed.
    pub new: Vec<(String, Counts)>,
    /// Listed, and over its listed count in some stage: (label, listed, found).
    pub rose: Vec<(String, Counts, Counts)>,
    /// Listed, and under its listed count in some stage, still over 8: (label, listed, found).
    pub shrank: Vec<(String, Counts, Counts)>,
    /// Listed, and no longer over 8: its entry can go.
    pub gone: Vec<String>,
}

impl Report {
    pub fn passed(&self) -> bool {
        self.new.is_empty() && self.rose.is_empty()
    }
}

/// Compares the pipelines a run found over 8 with the allow-list.
pub fn compare(allowed: &BTreeMap<String, Counts>, found: &BTreeMap<String, Counts>) -> Report {
    let mut report = Report::default();
    for (label, counts) in found {
        match allowed.get(label) {
            None => report.new.push((label.clone(), *counts)),
            Some(listed)
                if counts
                    .iter()
                    .zip(listed)
                    .any(|(found, listed)| found > listed) =>
            {
                report.rose.push((label.clone(), *listed, *counts))
            }
            Some(listed) if counts != listed => {
                report.shrank.push((label.clone(), *listed, *counts))
            }
            Some(_) => {}
        }
    }
    for label in allowed.keys() {
        if !found.contains_key(label) {
            report.gone.push(label.clone());
        }
    }
    report
}

fn show([vertex, fragment, compute]: Counts) -> String {
    format!("vertex {vertex}, fragment {fragment}, compute {compute}")
}

/// The report as lines for the log: failures first.
pub fn describe(report: &Report) -> Vec<String> {
    let mut lines = Vec::new();
    for (label, counts) in &report.new {
        lines.push(format!(
            "NEW: {label} is over 8 storage buffers in a stage ({}) and is not on {ALLOW_LIST}",
            show(*counts)
        ));
    }
    for (label, listed, counts) in &report.rose {
        lines.push(format!(
            "ROSE: {label} is at {}, over its listed {}",
            show(*counts),
            show(*listed)
        ));
    }
    for (label, listed, counts) in &report.shrank {
        lines.push(format!(
            "shrank: {label} is at {}, under its listed {}; lower its entry",
            show(*counts),
            show(*listed)
        ));
    }
    for label in &report.gone {
        lines.push(format!(
            "gone: {label} is within 8 in every stage now; remove its entry"
        ));
    }
    lines
}

// ---------- Tests and the cover ----------

/// One test: its package, its target (`lib` or `test:<name>`) and its name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
pub struct TestId {
    pub package: String,
    pub target: String,
    pub name: String,
}

impl TestId {
    /// The `cargo test` invocation that runs this test alone.
    pub fn invocation(&self) -> String {
        let target = match self.target.strip_prefix("test:") {
            Some(test) => format!("--test {test}"),
            None => "--lib".to_string(),
        };
        format!(
            "cargo test -p {} {target} -- {} --exact",
            self.package, self.name
        )
    }
}

/// One test of a `--full` run: how long it took and the pairs it created.
#[derive(Clone, Debug)]
pub struct TestRun {
    pub test: TestId,
    pub time: Duration,
    pub pairs: BTreeSet<Pair>,
}

/// What the cover could not do without a slow test: a pair only tests over [`SLOW`] create,
/// with the cheapest of them, which the cover keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlowOnly {
    pub pair: Pair,
    pub test: TestId,
    pub time: Duration,
}

/// A greedy set cover: tests are picked by the most new pairs a second until every pair in
/// `runs`, less `exempt` labels, is created. Tests over [`SLOW`] are left out unless one alone
/// creates a pair, and such pairs are reported. Picked tests are returned in a stable order.
pub fn cover(runs: &[TestRun], exempt: &BTreeSet<String>) -> (Vec<TestRun>, Vec<SlowOnly>) {
    let wanted = |pair: &Pair| !exempt.contains(&pair.0);
    let mut missing: BTreeSet<Pair> = runs
        .iter()
        .flat_map(|run| run.pairs.iter())
        .filter(|pair| wanted(pair))
        .cloned()
        .collect();
    let fast: Vec<&TestRun> = runs.iter().filter(|run| run.time <= SLOW).collect();
    let made_fast: BTreeSet<&Pair> = fast.iter().flat_map(|run| run.pairs.iter()).collect();
    let mut slow_only = Vec::new();
    let mut picked: Vec<TestRun> = Vec::new();
    // Pairs only slow tests make: the cheapest slow test for each, reported.
    for pair in missing.clone() {
        if made_fast.contains(&pair) {
            continue;
        }
        let cheapest = runs
            .iter()
            .filter(|run| run.pairs.contains(&pair))
            .min_by(|a, b| a.time.cmp(&b.time).then_with(|| a.test.cmp(&b.test)));
        if let Some(run) = cheapest {
            slow_only.push(SlowOnly {
                pair: pair.clone(),
                test: run.test.clone(),
                time: run.time,
            });
            if !picked.iter().any(|p| p.test == run.test) {
                picked.push(run.clone());
            }
        }
    }
    for run in &picked {
        for pair in &run.pairs {
            missing.remove(pair);
        }
    }
    while !missing.is_empty() {
        let best = fast
            .iter()
            .map(|run| {
                (
                    run,
                    run.pairs.iter().filter(|p| missing.contains(*p)).count(),
                )
            })
            .filter(|(_, new)| *new > 0)
            .max_by(|(a, an), (b, bn)| {
                // More new pairs a second; ties to the cheaper, then the earlier name.
                let rate = |run: &TestRun, n: usize| n as f64 / run.time.as_secs_f64().max(0.001);
                rate(a, *an)
                    .total_cmp(&rate(b, *bn))
                    .then_with(|| b.time.cmp(&a.time))
                    .then_with(|| b.test.cmp(&a.test))
            });
        let Some((run, _)) = best else { break };
        for pair in &run.pairs {
            missing.remove(pair);
        }
        picked.push((*run).clone());
    }
    // Drop any picked test whose pipelines the others already make, dearest first.
    let mut order: Vec<usize> = (0..picked.len()).collect();
    order.sort_by(|a, b| picked[*b].time.cmp(&picked[*a].time));
    let mut keep = vec![true; picked.len()];
    for index in order {
        let others: BTreeSet<&Pair> = picked
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index && keep[*other])
            .flat_map(|(_, run)| run.pairs.iter())
            .collect();
        if picked[index]
            .pairs
            .iter()
            .filter(|pair| wanted(pair))
            .all(|pair| others.contains(pair))
        {
            keep[index] = false;
        }
    }
    let mut picked: Vec<TestRun> = picked
        .into_iter()
        .zip(keep)
        .filter_map(|(run, keep)| keep.then_some(run))
        .collect();
    picked.sort_by(|a, b| a.test.cmp(&b.test));
    (picked, slow_only)
}

// ---------- The targets file ----------

/// A test-fixture pipeline the cover may leave out, with why.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Exempt {
    pub label: String,
    pub reason: String,
}

/// A crate that depends on `euc_renderer` and whose tests make a device but that the step
/// leaves out (G1), with why.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct CrateExempt {
    pub name: String,
    pub reason: String,
}

/// `ci/web-storage-targets.ron`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct Targets {
    #[serde(default)]
    pub exempt: Vec<Exempt>,
    /// G1's exemptions.
    #[serde(default)]
    pub exempt_crates: Vec<CrateExempt>,
    /// G2: the render features of [`CRATES`] when the file was derived, as `crate::Type`.
    #[serde(default)]
    pub features: Vec<String>,
    pub tests: Vec<TestId>,
}

impl Targets {
    pub fn parse(text: &str) -> Result<Targets, String> {
        ron::from_str(text).map_err(|err| format!("{TARGETS}: {err}"))
    }

    pub fn exempt_labels(&self) -> BTreeSet<String> {
        self.exempt.iter().map(|e| e.label.clone()).collect()
    }

    pub fn exempt_crates(&self) -> BTreeMap<String, String> {
        self.exempt_crates
            .iter()
            .map(|e| (e.name.clone(), e.reason.clone()))
            .collect()
    }
}

/// The targets file for a cover: each test with the pairs it is there for as a comment.
pub fn write_targets(
    cover: &[TestRun],
    kept: &Targets,
    features: &BTreeSet<String>,
    full_runs: usize,
    pair_count: usize,
    source: &str,
) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "// VER-42: the tests the pre-merge `web storage` step runs under the WebGPU profile. Derived\n\
         // by `cargo run -p xtask -- web-storage --full` ({source}): {} tests of {full_runs} that\n\
         // together create all {pair_count} (label, layout signature) pipelines the full run creates.\n\
         // Change it only by pasting a --full run's output, naming its log in the commit. A qa-lead\n\
         // path (reviews/p4w-ver42-budget-ruling.md).",
        cover.len()
    );
    out.push_str("(\n    exempt: [\n");
    for e in &kept.exempt {
        let _ = writeln!(
            out,
            "        (label: {:?}, reason: {:?}),",
            e.label, e.reason
        );
    }
    out.push_str("    ],\n    exempt_crates: [\n");
    for e in &kept.exempt_crates {
        let _ = writeln!(out, "        (name: {:?}, reason: {:?}),", e.name, e.reason);
    }
    out.push_str(
        "    ],\n    // G2: the render features these tests were derived over.\n    features: [\n",
    );
    for feature in features {
        let _ = writeln!(out, "        {feature:?},");
    }
    out.push_str("    ],\n    tests: [\n");
    for run in cover {
        let _ = writeln!(
            out,
            "        // {}: {:.1}s, {} pipelines: {}",
            run.test.invocation(),
            run.time.as_secs_f64(),
            run.pairs.len(),
            run.pairs
                .iter()
                .map(|(label, sig)| format!("{label}#{}", &sig[..sig.len().min(6)]))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let _ = writeln!(
            out,
            "        (package: {:?}, target: {:?}, name: {:?}),",
            run.test.package, run.test.target, run.test.name
        );
    }
    out.push_str("    ],\n)\n");
    out
}

/// The pairs of `runs` that the tests `targets` names do not create, less exempt labels.
pub fn uncovered(runs: &[TestRun], targets: &Targets) -> BTreeSet<Pair> {
    let exempt = targets.exempt_labels();
    let named: BTreeSet<&TestId> = targets.tests.iter().collect();
    let covered: BTreeSet<&Pair> = runs
        .iter()
        .filter(|run| named.contains(&run.test))
        .flat_map(|run| run.pairs.iter())
        .collect();
    runs.iter()
        .flat_map(|run| run.pairs.iter())
        .filter(|pair| !exempt.contains(&pair.0) && !covered.contains(pair))
        .cloned()
        .collect()
}

// ---------- The source checks: K2, N1, G1, G2 ----------

/// Files K2 skips, with why. `Device::headless()` there is on purpose.
const EXEMPT_FILES: &[(&str, &str)] = &[
    (
        "crates/rendering/euc_lighting/tests/bench.rs",
        "probes for a missing adapter on purpose",
    ),
    (
        "crates/rendering/euc_rhi/tests/web_profile.rs",
        "shows a device made outside the test constructors never takes the profile",
    ),
];

/// The crates K2 reads: [`CRATES`] and `euc_package`, whose PSO warm-up tests make devices.
const K2_EXTRA: &[&str] = &["euc_package"];

/// Every crate directory under `crates/<group>/`, by its name.
fn crate_dirs(root: &Path) -> BTreeMap<String, PathBuf> {
    let mut dirs = BTreeMap::new();
    let Ok(groups) = std::fs::read_dir(root.join("crates")) else {
        return dirs;
    };
    for group in groups.flatten() {
        let Ok(crates) = std::fs::read_dir(group.path()) else {
            continue;
        };
        for krate in crates.flatten() {
            let path = krate.path();
            if let Some(name) = path
                .file_name()
                .and_then(OsStr::to_str)
                .filter(|_| path.join("Cargo.toml").is_file())
            {
                dirs.insert(name.to_string(), path.clone());
            }
        }
    }
    dirs
}

fn shown(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// K2: test code in [`CRATES`] and `euc_package` makes GPU devices only through
/// `Device::headless_for_test`, `Device::for_test` or `DeviceDesc::for_test`, so the profile
/// reaches every test this step runs. Returns each place that does otherwise.
pub fn check_test_devices(root: &Path) -> Vec<String> {
    let dirs = crate_dirs(root);
    let mut found = Vec::new();
    for name in CRATES.iter().chain(K2_EXTRA) {
        let Some(dir) = dirs.get(*name) else {
            found.push(format!("{name}: no crate of that name under crates/"));
            continue;
        };
        for source in scan::read_crate(dir) {
            let name = shown(root, &source.path);
            if EXEMPT_FILES.iter().any(|(exempt, _)| *exempt == name) {
                continue;
            }
            for (number, what) in scan::devices_skipping_the_profile(&source) {
                found.push(format!("{name}:{number}: {what}"));
            }
        }
    }
    found
}

/// N1: no code outside `euc_rhi`, test code and the test-only features calls a test
/// constructor, so only test devices read `EUC_RHI_WEB_PROFILE` and `EUC_RHI_WEB_STORAGE_COUNT`.
pub fn check_test_constructors(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for (name, dir) in crate_dirs(root) {
        if name == "euc_rhi" {
            continue;
        }
        for source in scan::read_crate(&dir) {
            for (number, line) in scan::test_constructors_outside_tests(&source) {
                found.push(format!("{}:{number}: {line}", shown(root, &source.path)));
            }
        }
    }
    found
}

/// G2: the render features of [`CRATES`], as `crate::Type`.
pub fn render_features(root: &Path) -> BTreeSet<String> {
    let dirs = crate_dirs(root);
    CRATES
        .iter()
        .filter_map(|name| Some((*name, dirs.get(*name)?)))
        .flat_map(|(name, dir)| scan::render_features(name, &scan::read_crate(dir)))
        .collect()
}

/// G1: the crates with a normal dependency on `euc_renderer` whose tests make a device and that
/// are neither in [`CRATES`] nor exempt in the targets file.
fn unknown_renderer_crates(
    cargo: &OsStr,
    root: &Path,
    targets: &Targets,
) -> Result<Vec<String>, String> {
    let output = Command::new(cargo)
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(root)
        .stderr(Stdio::inherit())
        .output()
        .map_err(|err| format!("web-storage: cargo metadata: {err}"))?;
    if !output.status.success() {
        return Err("web-storage: cargo metadata failed".into());
    }
    let metadata: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|err| format!("web-storage: cargo metadata: {err}"))?;
    Ok(scan::unknown_renderer_crates(
        &scan::packages(&metadata),
        CRATES,
        &targets.exempt_crates(),
        scan::read_crate,
    ))
}

/// The source checks, before anything runs. Returns what failed.
fn source_checks(cargo: &OsStr, root: &Path, targets: &Targets, full: bool) -> Vec<String> {
    let mut problems = Vec::new();
    let skipping = check_test_devices(root);
    if !skipping.is_empty() {
        problems.push(format!(
            "test code makes a GPU device without the test constructors, so it never takes the \
             WebGPU profile; use Device::headless_for_test, Device::for_test or a desc from \
             DeviceDesc::for_test:\n  {}",
            skipping.join("\n  ")
        ));
    }
    let outside = check_test_constructors(root);
    if !outside.is_empty() {
        problems.push(format!(
            "a test constructor is called outside test code and the test-only features (N1):\n  {}",
            outside.join("\n  ")
        ));
    }
    match unknown_renderer_crates(cargo, root, targets) {
        Ok(unknown) if !unknown.is_empty() => problems.push(format!(
            "{} depend on euc_renderer and their tests make a device, but the step does not run \
             them: add them to CRATES (xtask/src/web_storage.rs) and run --full, or exempt them \
             in {TARGETS} with a reason (G1)",
            unknown.join(", ")
        )),
        Ok(_) => {}
        Err(err) => problems.push(err),
    }
    if !full {
        let known: BTreeSet<&String> = targets.features.iter().collect();
        let new: Vec<String> = render_features(root)
            .into_iter()
            .filter(|feature| !known.contains(feature))
            .collect();
        if !new.is_empty() {
            problems.push(format!(
                "a new render feature ({}): run --full and re-derive {TARGETS} (G2)",
                new.join(", ")
            ));
        }
    }
    problems
}

// ---------- Running ----------

/// How the step was asked to run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Args {
    /// Every test, then the cover and the drift check.
    pub full: bool,
    /// Without the profile (the native count, for the profile-only comparison).
    pub native: bool,
    /// Writes every pair found, one a line, to this file.
    pub out: Option<PathBuf>,
}

impl Args {
    pub fn parse(args: Vec<String>) -> Result<Args, String> {
        let mut parsed = Args::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--full" => parsed.full = true,
                "--native" => parsed.native = true,
                "--out" => {
                    parsed.out = Some(PathBuf::from(args.next().ok_or("--out needs a file")?))
                }
                other => return Err(format!("web-storage: unknown argument {other}")),
            }
        }
        Ok(parsed)
    }
}

/// A test binary of one of [`CRATES`].
#[derive(Clone, Debug)]
struct Binary {
    package: String,
    target: String,
    exe: PathBuf,
    manifest_dir: PathBuf,
}

/// Builds the workspace's test binaries as ci's test step does (nothing compiles after it) and
/// returns those of [`CRATES`]' lib and integration-test targets.
fn build(cargo: &OsStr, root: &Path) -> Result<Vec<Binary>, String> {
    let output = Command::new(cargo)
        .args([
            "test",
            "--workspace",
            "--no-run",
            "--message-format=json-render-diagnostics",
        ])
        .current_dir(root)
        .stderr(Stdio::inherit())
        .output()
        .map_err(|err| format!("web-storage: could not start cargo: {err}"))?;
    if !output.status.success() {
        return Err("web-storage: the test binaries did not build".into());
    }
    let mut binaries = Vec::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if message["reason"] != "compiler-artifact" || message["profile"]["test"] != true {
            continue;
        }
        let Some(exe) = message["executable"].as_str() else {
            continue;
        };
        let package = message["target"]["name"].as_str().unwrap_or_default();
        let kinds: Vec<&str> = message["target"]["kind"]
            .as_array()
            .map(|kinds| kinds.iter().filter_map(|k| k.as_str()).collect())
            .unwrap_or_default();
        let manifest = PathBuf::from(message["manifest_path"].as_str().unwrap_or_default());
        let package_name = manifest
            .parent()
            .and_then(|dir| dir.file_name())
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        if !CRATES.contains(&package_name.as_str()) {
            continue;
        }
        let target = if kinds.contains(&"test") {
            format!("test:{package}")
        } else if kinds.iter().any(|k| *k == "lib" || *k == "rlib") {
            "lib".to_string()
        } else {
            continue;
        };
        binaries.push(Binary {
            package: package_name,
            target,
            exe: PathBuf::from(exe),
            manifest_dir: manifest.parent().map(Path::to_path_buf).unwrap_or_default(),
        });
    }
    binaries.sort_by(|a, b| (&a.package, &a.target).cmp(&(&b.package, &b.target)));
    Ok(binaries)
}

fn command(binary: &Binary, native: bool) -> Command {
    let mut command = Command::new(&binary.exe);
    command
        .current_dir(&binary.manifest_dir)
        .env("CARGO_MANIFEST_DIR", &binary.manifest_dir)
        .env("CARGO_PKG_NAME", &binary.package)
        .env(WEB_STORAGE_COUNT_VAR, LIFTED.to_string());
    if native {
        command.env_remove(WEB_PROFILE_VAR);
    } else {
        command.env(WEB_PROFILE_VAR, "1");
    }
    command
}

/// The tests a binary runs by default (ignored ones left out).
fn list(binary: &Binary) -> Result<Vec<String>, String> {
    let names = |extra: &[&str]| -> Result<BTreeSet<String>, String> {
        let output = Command::new(&binary.exe)
            .args(["--list", "--format", "terse"])
            .args(extra)
            .current_dir(&binary.manifest_dir)
            .output()
            .map_err(|err| format!("{}: {err}", binary.exe.display()))?;
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| line.strip_suffix(": test"))
            .map(str::to_string)
            .collect())
    };
    let all = names(&[])?;
    let ignored = names(&["--ignored"])?;
    Ok(all.difference(&ignored).cloned().collect())
}

/// What one process of a test binary did.
struct Ran {
    time: Duration,
    logged: Vec<Logged>,
    counted: bool,
    profiled: bool,
    failed: Option<String>,
}

/// Runs the named tests of `binary` in one process.
fn run_tests(binary: &Binary, names: &[String], native: bool) -> Result<Ran, String> {
    let started = Instant::now();
    let output = command(binary, native)
        .args(names)
        .arg("--exact")
        .output()
        .map_err(|err| format!("{}: {err}", binary.exe.display()))?;
    let time = started.elapsed();
    let stderr = String::from_utf8_lossy(&output.stderr);
    let adapter = stderr.lines().find(|line| line.contains(ADAPTER_LINE));
    let failed = (!output.status.success()).then(|| {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let tail: Vec<&str> = stdout.lines().rev().take(30).collect();
        tail.into_iter().rev().collect::<Vec<_>>().join("\n")
    });
    Ok(Ran {
        time,
        logged: stderr.lines().filter_map(parse_line).collect(),
        counted: adapter.is_some_and(|line| line.contains(COUNTING_NOTE)),
        profiled: adapter.is_some_and(|line| line.contains(PROFILE_NOTE)),
        failed,
    })
}

/// Runs `jobs` on [`jobs()`] threads, in order of the returned results.
fn parallel<T: Send + 'static, R: Send + 'static>(
    jobs: Vec<T>,
    work: impl Fn(T) -> R + Send + Sync + 'static,
) -> Vec<R> {
    let total = jobs.len();
    let queue = Arc::new(Mutex::new(jobs.into_iter().enumerate().collect::<Vec<_>>()));
    queue.lock().map(|mut q| q.reverse()).ok();
    let results = Arc::new(Mutex::new(Vec::with_capacity(total)));
    let work = Arc::new(work);
    let threads: Vec<_> = (0..self::jobs())
        .map(|_| {
            let queue = Arc::clone(&queue);
            let results = Arc::clone(&results);
            let work = Arc::clone(&work);
            std::thread::spawn(move || loop {
                let next = queue.lock().ok().and_then(|mut q| q.pop());
                let Some((index, job)) = next else { break };
                let result = work(job);
                if let Ok(mut results) = results.lock() {
                    results.push((index, result));
                }
            })
        })
        .collect();
    for thread in threads {
        let _ = thread.join();
    }
    let mut results = Arc::try_unwrap(results)
        .ok()
        .and_then(|m| m.into_inner().ok())
        .unwrap_or_default();
    results.sort_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, result)| result).collect()
}

fn write_pairs(path: &Path, found: &BTreeMap<Pair, Counts>) -> Result<(), String> {
    let mut text = String::new();
    for ((label, sig), [v, f, c]) in found {
        let _ = writeln!(text, "{label} {sig} {v} {f} {c}");
    }
    std::fs::write(path, text).map_err(|err| format!("{}: {err}", path.display()))
}

/// Runs the step. Returns the summary line, or what failed.
pub fn run(root: &Path, cargo: &OsStr, args: &Args) -> Result<String, String> {
    let allowed = parse_allow_list(
        &std::fs::read_to_string(root.join(ALLOW_LIST))
            .map_err(|err| format!("web-storage: cannot read {ALLOW_LIST}: {err}"))?,
    )?;
    let targets = Targets::parse(
        &std::fs::read_to_string(root.join(TARGETS))
            .map_err(|err| format!("web-storage: cannot read {TARGETS}: {err}"))?,
    )?;
    let problems = source_checks(cargo, root, &targets, args.full);
    if !problems.is_empty() {
        return Err(format!(
            "web-storage: {}",
            problems.join("\n\nweb-storage: ")
        ));
    }
    let mode = if args.native {
        "native"
    } else {
        "WebGPU profile"
    };
    let started = Instant::now();
    let binaries = build(cargo, root)?;
    let built = started.elapsed();
    println!(
        "web-storage: {} test binaries of {} crates built or found in {}s",
        binaries.len(),
        CRATES.len(),
        built.as_secs()
    );
    let started = Instant::now();
    let native = args.native;

    // The jobs: one process a test in --full, one a binary otherwise.
    let mut jobs: Vec<(Binary, Vec<String>)> = Vec::new();
    if args.full {
        for binary in &binaries {
            for name in list(binary)? {
                jobs.push((binary.clone(), vec![name]));
            }
        }
    } else {
        let mut by_binary: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        for test in &targets.tests {
            by_binary
                .entry((test.package.clone(), test.target.clone()))
                .or_default()
                .push(test.name.clone());
        }
        for ((package, target), names) in by_binary {
            let binary = binaries
                .iter()
                .find(|b| b.package == package && b.target == target)
                .ok_or_else(|| {
                    format!("web-storage: {TARGETS} names {package} {target}, which is not built")
                })?;
            let known = list(binary)?;
            for name in &names {
                if !known.contains(name) {
                    return Err(format!(
                        "web-storage: {TARGETS} names {package} {target} {name}, which is not a \
                         test there; run --full for a new cover"
                    ));
                }
            }
            jobs.push((binary.clone(), names));
        }
    }
    let test_count: usize = jobs.iter().map(|(_, names)| names.len()).sum();
    println!(
        "web-storage: running {test_count} tests in {} processes ({mode}, {} at a time)",
        jobs.len(),
        self::jobs()
    );
    let results = parallel(jobs.clone(), move |(binary, names)| {
        let ran = run_tests(&binary, &names, native);
        if let Ok(ran) = &ran {
            println!(
                "web-storage: {} {} {} in {:.1}s, {} pipelines{}",
                binary.package,
                binary.target,
                if names.len() == 1 {
                    names[0].clone()
                } else {
                    format!("({} tests)", names.len())
                },
                ran.time.as_secs_f64(),
                ran.logged.len(),
                if ran.failed.is_some() { ", FAILED" } else { "" }
            );
        }
        ran
    });

    let mut runs = Vec::new();
    let mut failures = Vec::new();
    let mut logged = Vec::new();
    let (mut counted, mut profiled) = (false, false);
    for ((binary, names), result) in jobs.iter().zip(results) {
        let ran = result?;
        counted |= ran.counted;
        profiled |= ran.profiled;
        if let Some(tail) = &ran.failed {
            failures.push(format!(
                "{} {} {}:\n{tail}",
                binary.package,
                binary.target,
                names.join(" ")
            ));
        }
        if args.full {
            runs.push(TestRun {
                test: TestId {
                    package: binary.package.clone(),
                    target: binary.target.clone(),
                    name: names[0].clone(),
                },
                time: ran.time,
                pairs: pairs(&ran.logged).into_keys().collect(),
            });
        }
        logged.extend(ran.logged);
    }
    let elapsed = started.elapsed();
    if !failures.is_empty() {
        return Err(format!(
            "web-storage: {} test processes failed ({mode}):\n{}",
            failures.len(),
            failures.join("\n\n")
        ));
    }
    if !counted {
        return Ok(format!(
            "web-storage ok (skipped: no test made a counting GPU device, so nothing was \
             counted; no adapter?) in {}s",
            elapsed.as_secs()
        ));
    }
    if !native && !profiled {
        return Err("web-storage: the devices did not take the WebGPU profile".into());
    }
    let found = pairs(&logged);
    if let Some(path) = &args.out {
        write_pairs(path, &found)?;
    }
    let over = over_limit(&found);
    let mut problems = Vec::new();
    if native {
        for (label, counts) in &over {
            println!("web-storage: natively over 8: {label} ({})", show(*counts));
        }
    } else {
        let report = compare(&allowed, &over);
        for line in describe(&report) {
            println!("web-storage: {line}");
        }
        if !report.passed() {
            problems.push(format!(
                "{} new and {} risen over WebGPU's 8 storage buffers per stage",
                report.new.len(),
                report.rose.len()
            ));
        }
    }

    if args.full {
        let exempt = targets.exempt_labels();
        let (new_cover, slow_only) = cover(&runs, &exempt);
        for slow in &slow_only {
            println!(
                "web-storage: only slow tests create {} ({}); the cover keeps {} {} {} ({:.0}s); \
                 a cheap test that makes it would replace it",
                slow.pair.0,
                slow.pair.1,
                slow.test.package,
                slow.test.target,
                slow.test.name,
                slow.time.as_secs_f64()
            );
        }
        let features = render_features(root);
        let text = write_targets(
            &new_cover,
            &targets,
            &features,
            runs.len(),
            found.len(),
            &format!("{mode}, {} tests", runs.len()),
        );
        let dir = crate::target_guard::target_dir(root).join("web-storage");
        let _ = std::fs::create_dir_all(&dir);
        let candidate = dir.join(if native {
            "targets-native.ron"
        } else {
            "targets.ron"
        });
        std::fs::write(&candidate, &text)
            .map_err(|err| format!("{}: {err}", candidate.display()))?;
        let cover_time: f64 = new_cover.iter().map(|r| r.time.as_secs_f64()).sum();
        println!(
            "web-storage: the cover is {} tests of {} ({:.0}s of {:.0}s), written to {}",
            new_cover.len(),
            runs.len(),
            cover_time,
            runs.iter().map(|r| r.time.as_secs_f64()).sum::<f64>(),
            candidate.display()
        );
        let unlisted: Vec<&String> = features
            .iter()
            .filter(|feature| !targets.features.contains(feature))
            .collect();
        if !unlisted.is_empty() {
            problems.push(format!(
                "{TARGETS} does not list the render features {}; replace it with {}",
                unlisted
                    .iter()
                    .map(|f| f.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
                candidate.display()
            ));
        }
        let missing = uncovered(&runs, &targets);
        if !missing.is_empty() {
            for (label, sig) in &missing {
                println!("web-storage: {TARGETS} does not create {label} ({sig})");
            }
            problems.push(format!(
                "{TARGETS} misses {} pipelines the full run creates; replace it with {}",
                missing.len(),
                candidate.display()
            ));
        }
    }
    if !args.full && elapsed > BUDGET {
        println!(
            "web-storage: warning: took {}s, over its {}s budget; trim {TARGETS}",
            elapsed.as_secs(),
            BUDGET.as_secs()
        );
    }
    if problems.is_empty() {
        Ok(format!(
            "web-storage ok ({mode}{}): {} pipelines in {test_count} tests, {} over 8 storage \
             buffers in a stage{}, in {}s",
            if args.full { ", full" } else { "" },
            found.len(),
            over.len(),
            if native {
                String::new()
            } else {
                format!(", all on {ALLOW_LIST}")
            },
            elapsed.as_secs()
        ))
    } else {
        Err(format!("web-storage: {}", problems.join("; ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(entries: &[(&str, Counts)]) -> BTreeMap<String, Counts> {
        entries
            .iter()
            .map(|(label, counts)| (label.to_string(), *counts))
            .collect()
    }

    fn line(label: &str, sig: &str, [v, f, c]: Counts) -> String {
        format!("{COUNT_LINE} {label} sig={sig} vertex={v} fragment={f} compute={c} test=t")
    }

    #[test]
    fn logged_lines_are_read_and_merged_by_label_and_signature() {
        let lines = [
            "test something ... ok".to_string(),
            line("geometry.cull", "aa", [3, 3, 10]),
            format!("prefix noise {}", line("geometry.cull", "aa", [3, 9, 8])),
            line("geometry.cull", "bb", [3, 3, 7]),
            line("a label", "cc", [9, 0, 0]),
        ];
        let logged: Vec<Logged> = lines.iter().filter_map(|l| parse_line(l)).collect();
        assert_eq!(logged.len(), 4);
        assert_eq!(logged[3].label, "a label");
        assert_eq!(logged[3].thread, "t");
        let found = pairs(&logged);
        assert_eq!(found.len(), 3);
        assert_eq!(
            found[&("geometry.cull".to_string(), "aa".to_string())],
            [3, 9, 10]
        );
        assert_eq!(
            over_limit(&found),
            list(&[("a label", [9, 0, 0]), ("geometry.cull", [3, 9, 10])])
        );
    }

    #[test]
    fn a_pipeline_added_over_8_fails() {
        let allowed = list(&[("geometry.cull", [3, 3, 10])]);
        let found = list(&[("geometry.cull", [3, 3, 10]), ("new.pass", [3, 9, 3])]);
        let report = compare(&allowed, &found);
        assert!(!report.passed());
        assert_eq!(report.new, vec![("new.pass".to_string(), [3, 9, 3])]);
        assert!(describe(&report)[0].starts_with("NEW: new.pass"));
    }

    #[test]
    fn a_listed_pipeline_that_rises_fails() {
        let allowed = list(&[("geometry.cull", [3, 3, 10])]);
        let report = compare(&allowed, &list(&[("geometry.cull", [3, 3, 11])]));
        assert!(!report.passed());
        assert_eq!(
            report.rose,
            vec![("geometry.cull".to_string(), [3, 3, 10], [3, 3, 11])]
        );
        // Rising in one stage fails even when another shrank.
        let report = compare(&allowed, &list(&[("geometry.cull", [9, 3, 9])]));
        assert!(!report.passed());
    }

    #[test]
    fn a_pipeline_that_shrinks_or_leaves_passes_and_is_printed() {
        let allowed = list(&[
            ("geometry.cull", [3, 3, 10]),
            ("geometry.meshlet_cull", [3, 3, 9]),
        ]);
        let report = compare(&allowed, &list(&[("geometry.cull", [3, 3, 9])]));
        assert!(report.passed());
        assert_eq!(
            report.shrank,
            vec![("geometry.cull".to_string(), [3, 3, 10], [3, 3, 9])]
        );
        assert_eq!(report.gone, vec!["geometry.meshlet_cull".to_string()]);
        let printed = describe(&report);
        assert!(printed
            .iter()
            .any(|line| line.starts_with("shrank: geometry.cull")));
        assert!(printed
            .iter()
            .any(|line| line.starts_with("gone: geometry.meshlet_cull")));
    }

    #[test]
    fn a_label_listed_twice_is_refused() {
        let text = r#"[
            (pipeline: "a", vertex: 1, fragment: 1, compute: 9),
            (pipeline: "a", vertex: 1, fragment: 1, compute: 9),
        ]"#;
        assert!(parse_allow_list(text).unwrap_err().contains("listed twice"));
    }

    fn checked_in() -> BTreeMap<String, Counts> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        parse_allow_list(&std::fs::read_to_string(root.join(ALLOW_LIST)).unwrap()).unwrap()
    }

    /// The allow-list cannot grow: every entry is one of REND-48's recount, at or under its
    /// count in every stage. Growing it means changing this test too, in the open.
    #[test]
    fn the_allow_list_never_grows() {
        let recount = list(RECOUNT);
        for (label, counts) in checked_in() {
            let Some(was) = recount.get(&label) else {
                panic!("{label} is on {ALLOW_LIST} but not in REND-48's recount");
            };
            assert!(
                counts.iter().zip(was).all(|(now, was)| now <= was),
                "{label} is listed at {counts:?}, over the recount's {was:?}"
            );
        }
    }

    /// D1 (`reviews/done-sweep/p4w-batch-a-ruling.md` Q4): the first allow-list had no
    /// renderer, materials or character entry, which showed REND-48's, MAT-24's and CHAR-24's
    /// entries gone. GEOM-28 brought the last entries within 8, so the list is empty and stays
    /// so: a pipeline over 8 now fails the step, whatever its module (`reviews/p4w-pr919-review.md`).
    #[test]
    fn the_allow_list_is_empty() {
        let listed = checked_in();
        assert!(
            listed.is_empty(),
            "ci/web-storage-allow.ron lists {:?}; it is held empty since GEOM-28",
            listed.keys().collect::<Vec<_>>()
        );
    }

    fn test(name: &str, secs: u64, made: &[&str]) -> TestRun {
        TestRun {
            test: TestId {
                package: "p".into(),
                target: "test:t".into(),
                name: name.into(),
            },
            time: Duration::from_secs(secs),
            pairs: made
                .iter()
                .map(|label| (label.to_string(), "s".to_string()))
                .collect(),
        }
    }

    fn names(runs: &[TestRun]) -> Vec<&str> {
        runs.iter().map(|run| run.test.name.as_str()).collect()
    }

    #[test]
    fn the_cover_takes_the_cheapest_tests_that_make_every_pipeline() {
        let runs = [
            test("big", 30, &["a", "b", "c", "d"]),
            test("ab", 2, &["a", "b"]),
            test("cd", 2, &["c", "d"]),
            test("a_again", 1, &["a"]),
            test("none", 1, &[]),
        ];
        let (picked, slow) = cover(&runs, &BTreeSet::new());
        assert_eq!(names(&picked), ["ab", "cd"]);
        assert!(slow.is_empty());
        let targets = Targets {
            tests: picked.iter().map(|run| run.test.clone()).collect(),
            ..Targets::default()
        };
        assert!(uncovered(&runs, &targets).is_empty());
        let short = Targets {
            tests: vec![runs[1].test.clone()],
            ..Targets::default()
        };
        assert_eq!(
            uncovered(&runs, &short),
            [
                ("c".to_string(), "s".to_string()),
                ("d".to_string(), "s".to_string())
            ]
            .into_iter()
            .collect()
        );
    }

    #[test]
    fn a_slow_test_is_kept_only_for_what_it_alone_makes_and_is_reported() {
        let runs = [
            test("slow_a", 600, &["a", "rare"]),
            test("slower", 900, &["rare"]),
            test("fast_a", 2, &["a"]),
        ];
        let (picked, slow) = cover(&runs, &BTreeSet::new());
        assert_eq!(names(&picked), ["slow_a"]);
        assert_eq!(slow.len(), 1);
        assert_eq!(slow[0].pair.0, "rare");
        assert_eq!(slow[0].test.name, "slow_a");
        // An exempt fixture label needs no test at all.
        let exempt: BTreeSet<String> = ["rare".to_string()].into_iter().collect();
        let (picked, slow) = cover(&runs, &exempt);
        assert_eq!(names(&picked), ["fast_a"]);
        assert!(slow.is_empty());
    }

    #[test]
    fn the_targets_file_round_trips() {
        let runs = [test("ab", 2, &["a", "b"])];
        let kept = Targets {
            exempt: vec![Exempt {
                label: "test.pane".into(),
                reason: "a fixture".into(),
            }],
            exempt_crates: vec![CrateExempt {
                name: "euc_tool".into(),
                reason: "makes no renderer".into(),
            }],
            ..Targets::default()
        };
        let features = BTreeSet::from(["euc_x::XFeature".to_string()]);
        let text = write_targets(&runs, &kept, &features, 10, 2, "a log");
        let parsed = Targets::parse(&text).unwrap();
        assert_eq!(parsed.tests, vec![runs[0].test.clone()]);
        assert_eq!(parsed.exempt[0].label, "test.pane");
        assert_eq!(parsed.exempt_crates, kept.exempt_crates);
        assert_eq!(parsed.features, ["euc_x::XFeature"]);
        assert!(
            text.contains("// cargo test -p p --test t -- ab --exact: 2.0s, 2 pipelines: a#s, b#s")
        );
        assert_eq!(
            runs[0].test.invocation(),
            "cargo test -p p --test t -- ab --exact"
        );
    }

    /// The checked-in targets file parses and names each test once.
    #[test]
    fn the_checked_in_targets_parse() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        let targets =
            Targets::parse(&std::fs::read_to_string(root.join(TARGETS)).unwrap()).unwrap();
        let unique: BTreeSet<&TestId> = targets.tests.iter().collect();
        assert_eq!(unique.len(), targets.tests.len());
        for test in &targets.tests {
            assert!(CRATES.contains(&test.package.as_str()), "{test:?}");
        }
    }

    #[test]
    fn arguments_parse() {
        assert_eq!(Args::parse(vec![]).unwrap(), Args::default());
        let args = Args::parse(
            ["--full", "--native", "--out", "x.txt"]
                .map(String::from)
                .to_vec(),
        )
        .unwrap();
        assert!(args.full && args.native);
        assert_eq!(args.out, Some(PathBuf::from("x.txt")));
        assert!(Args::parse(vec!["--fast".into()]).is_err());
    }

    /// A crate in memory: `(path under the crate, text)`.
    fn fixture(files: &[(&str, &str)]) -> Vec<scan::Source> {
        let dir = PathBuf::from("/c");
        scan::sources(
            &dir,
            files
                .iter()
                .map(|(path, text)| (dir.join(path), text.to_string()))
                .collect(),
        )
    }

    fn skipping(sources: &[scan::Source], file: &str) -> Vec<usize> {
        let source = sources
            .iter()
            .find(|s| s.path.ends_with(file))
            .expect("the fixture's file");
        scan::devices_skipping_the_profile(source)
            .into_iter()
            .map(|(line, _)| line)
            .collect()
    }

    #[test]
    fn test_devices_that_skip_the_profile_are_found() {
        let src = "fn tool() { Device::headless(); }\n\
                   #[cfg(test)]\n\
                   mod tests {\n\
                   \x20   fn a() { Device::headless(); }\n\
                   \x20   fn b() { let d = DeviceDesc::default(); }\n\
                   \x20   fn c() { assert_eq!(DeviceDesc::default().staging, x); }\n\
                   \x20   fn d() { Device::headless_for_test(); }\n\
                   }\n";
        let crate_ = fixture(&[("src/lib.rs", src), ("tests/gpu.rs", src)]);
        assert_eq!(
            skipping(&crate_, "src/lib.rs"),
            [4, 5],
            "the tool's own device is not test code"
        );
        assert_eq!(skipping(&crate_, "tests/gpu.rs"), [1, 4, 5]);
    }

    /// C2 (reviews/p4w-pr914-review.md) 2: a test module declared out of line, by name or by
    /// `#[path]`, is test code, and so is a module it declares.
    #[test]
    fn an_out_of_line_test_module_is_test_code() {
        let crate_ = fixture(&[
            ("src/lib.rs", "pub mod gpu;\n"),
            (
                "src/gpu/mod.rs",
                "fn x() {}\n#[cfg(test)]\nmod chunks_tests;\n#[cfg(test)]\n#[path = \"other.rs\"]\nmod renamed;\n",
            ),
            ("src/gpu/chunks_tests.rs", "mod deeper;\nfn t() { Device::headless(); }\n"),
            ("src/gpu/chunks_tests/deeper.rs", "fn t() { Device::headless(); }\n"),
            ("src/gpu/other.rs", "fn t() { Device::headless(); }\n"),
            ("src/gpu/shipped.rs", "fn t() { Device::headless(); }\n"),
        ]);
        assert_eq!(skipping(&crate_, "chunks_tests.rs"), [2]);
        assert_eq!(skipping(&crate_, "deeper.rs"), [1]);
        assert_eq!(skipping(&crate_, "other.rs"), [1]);
        assert!(
            skipping(&crate_, "shipped.rs").is_empty(),
            "not declared from test code"
        );
    }

    /// C2 3: a `DeviceDesc` literal must be based on `DeviceDesc::for_test()`, and a device must
    /// be made from a desc seen to come from it, across lines.
    #[test]
    fn a_desc_not_from_for_test_is_found() {
        let src = "#[cfg(test)]\n\
                   mod tests {\n\
                   \x20   fn a() { let d = Device::headless_with(&DeviceDesc {\n\
                   \x20       label: \"x\".into(),\n\
                   \x20       ..Default::default()\n\
                   \x20   }); }\n\
                   \x20   fn b() { Device::headless_with(&DeviceDesc { label: \"x\".into(), ..DeviceDesc::for_test() }); }\n\
                   \x20   fn c() { let desc = DeviceDesc { max_frames_in_flight: 2, label: \"y\".into(), staging: s, pso_cache: None, compressed_textures: true, web_profile: false, web_profile_storage_per_stage: None }; Device::headless_with(&desc); }\n\
                   \x20   fn d() { let mut desc = DeviceDesc::for_test();\n\
                   \x20       desc.label = \"z\".into();\n\
                   \x20       instance.create_device(id, &desc); }\n\
                   \x20   fn e(desc: &DeviceDesc) { Device::for_test(Device::headless_with(desc)); }\n\
                   \x20   fn f() { instance.create_device_async(\n\
                   \x20       id,\n\
                   \x20       &made_elsewhere(),\n\
                   \x20   ); }\n\
                   \x20   fn helper() -> DeviceDesc { DeviceDesc::for_test() }\n\
                   }\n";
        let crate_ = fixture(&[("src/lib.rs", src)]);
        assert_eq!(skipping(&crate_, "src/lib.rs"), [3, 8, 13]);
        // Another crate's DeviceDesc (an input device) is not the RHI's.
        let input = "use euc_platform::{DeviceDesc, RawInput};\n\
                     fn t() { raw.connect(DeviceDesc { kind: Pad, ..Default::default() }); }\n\
                     fn u() { Device::headless_with(&euc_rhi::DeviceDesc { ..Default::default() }); }\n";
        let crate_ = fixture(&[("tests/input.rs", input)]);
        assert_eq!(skipping(&crate_, "tests/input.rs"), [3]);
    }

    /// C2 4: every test module counts, whatever its cfg form; `any` and `not` do not.
    #[test]
    fn every_test_only_cfg_starts_test_code() {
        assert!(scan::test_only_cfg("#[cfg(test)]"));
        assert!(scan::test_only_cfg("#[cfg(all(test, feature = \"gpu\"))]"));
        assert!(scan::test_only_cfg(
            "#[cfg(all(not(target_arch = \"wasm32\"), test))]"
        ));
        assert!(scan::test_only_cfg("#[cfg(feature = \"test-support\")]"));
        assert!(scan::test_only_cfg(
            "#[cfg(any(test, feature = \"test-scene\"))]"
        ));
        assert!(!scan::test_only_cfg(
            "#[cfg(any(test, feature = \"tools\"))]"
        ));
        assert!(!scan::test_only_cfg("#[cfg(not(test))]"));
        assert!(!scan::test_only_cfg("#[cfg_attr(test, derive(Debug))]"));
        let src = "#[cfg(test)]\n\
                   mod first { fn a() {} }\n\
                   fn shipped() { Device::headless(); }\n\
                   #[cfg(all(test, not(target_arch = \"wasm32\")))]\n\
                   mod second {\n\
                   \x20   fn b() { let s = \"}\"; Device::headless(); }\n\
                   }\n\
                   impl X {\n\
                   \x20   #[cfg(test)]\n\
                   \x20   fn helper() { Device::headless(); }\n\
                   }\n";
        let crate_ = fixture(&[("src/lib.rs", src)]);
        assert_eq!(skipping(&crate_, "src/lib.rs"), [6, 10]);
    }

    /// C2 1: K2 reads every crate the step runs, euc_ui under crates/gameplay among them.
    #[test]
    fn k2_reads_every_crate_the_step_runs() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        let dirs = crate_dirs(&root);
        for name in CRATES.iter().chain(K2_EXTRA) {
            assert!(dirs.contains_key(*name), "{name}");
        }
        assert!(dirs["euc_ui"].ends_with("crates/gameplay/euc_ui"));
    }

    /// N1: a test constructor outside test code and the test-only features is found.
    #[test]
    fn test_constructors_outside_tests_are_found() {
        let src = "pub fn tool() { Device::headless_for_test(); }\n\
                   #[cfg(feature = \"test-scene\")]\n\
                   pub fn scene() { Device::headless_for_test(); }\n\
                   #[cfg(test)]\n\
                   mod tests { fn t() { DeviceDesc::for_test(); } }\n\
                   // Device::for_test( in a comment\n";
        let crate_ = fixture(&[("src/lib.rs", src)]);
        let found: Vec<usize> = scan::test_constructors_outside_tests(&crate_[0])
            .into_iter()
            .map(|(line, _)| line)
            .collect();
        assert_eq!(found, [1]);
    }

    /// G1: a crate with a normal dependency on euc_renderer whose tests make a device fails
    /// unless it is in CRATES or exempt; a dev-dependency or no device does not.
    #[test]
    fn a_crate_that_makes_renderers_outside_the_step_is_found() {
        let metadata = serde_json::json!({ "packages": [
            { "name": "euc_new", "manifest_path": "/w/new/Cargo.toml",
              "dependencies": [{ "name": "euc_renderer", "kind": null }] },
            { "name": "euc_dev_only", "manifest_path": "/w/dev/Cargo.toml",
              "dependencies": [{ "name": "euc_renderer", "kind": "dev" }] },
            { "name": "euc_no_device", "manifest_path": "/w/none/Cargo.toml",
              "dependencies": [{ "name": "euc_renderer", "kind": null }] },
            { "name": "euc_renderer_user", "manifest_path": "/w/user/Cargo.toml",
              "dependencies": [{ "name": "euc_renderer", "kind": null }] },
            { "name": "euc_exempt", "manifest_path": "/w/exempt/Cargo.toml",
              "dependencies": [{ "name": "euc_renderer", "kind": null }] },
        ]});
        let packages = scan::packages(&metadata);
        let read = |dir: &Path| {
            let text = if dir.ends_with("none") {
                "fn f() {}\n"
            } else {
                "#[cfg(test)]\nmod tests { fn t() { Device::headless_for_test(); } }\n"
            };
            scan::sources(dir, vec![(dir.join("src/lib.rs"), text.to_string())])
        };
        let exempt = BTreeMap::from([("euc_exempt".to_string(), "why".to_string())]);
        assert_eq!(
            scan::unknown_renderer_crates(&packages, &["euc_renderer_user"], &exempt, read),
            ["euc_new"]
        );
    }

    /// G1 on the tree: every crate that makes a renderer in its tests is run or exempt.
    #[test]
    fn every_crate_that_makes_renderers_is_run() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let targets =
            Targets::parse(&std::fs::read_to_string(root.join(TARGETS)).unwrap()).unwrap();
        assert_eq!(
            unknown_renderer_crates(&cargo, &root, &targets).unwrap(),
            Vec::<String>::new()
        );
    }

    /// G2: render features are read from non-test code, and the checked-in targets file lists
    /// every one of the tree's.
    #[test]
    fn render_features_are_found_and_listed() {
        let src = "impl RenderFeature for SkyFeature {\n}\n\
                   impl<T: Send> euc_renderer::RenderFeature for Generic<T> {}\n\
                   impl Other for NotOne {}\n\
                   #[cfg(test)]\n\
                   mod tests { impl RenderFeature for TestOnly {} }\n";
        let crate_ = fixture(&[("src/lib.rs", src)]);
        assert_eq!(
            scan::render_features("euc_x", &crate_),
            BTreeSet::from([
                "euc_x::Generic".to_string(),
                "euc_x::SkyFeature".to_string()
            ])
        );
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        let targets =
            Targets::parse(&std::fs::read_to_string(root.join(TARGETS)).unwrap()).unwrap();
        let listed: BTreeSet<String> = targets.features.into_iter().collect();
        let found = render_features(&root);
        assert!(!found.is_empty());
        let missing: Vec<&String> = found.difference(&listed).collect();
        assert!(missing.is_empty(), "run --full and re-derive: {missing:?}");
    }

    /// N1 on the tree.
    #[test]
    fn the_test_constructors_stay_in_test_code() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        assert_eq!(check_test_constructors(&root), Vec::<String>::new());
    }

    /// K2 on the tree as it is: every test device under crates/rendering and euc_package takes
    /// the profile.
    #[test]
    fn the_rendering_tests_make_their_devices_with_the_profile() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        assert_eq!(check_test_devices(&root), Vec::<String>::new());
    }
}
