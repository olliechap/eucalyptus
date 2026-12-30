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
//!   new cover. Over 2 hours on 4 cores; required at each rendering done-sweep and before VER-32.
//!   `--full --part <dir> [--crates a,b]` runs it a crate at a time and can be stopped and run
//!   again, and `--full --join <dir>` ends the run from the parts, with `--update` too (VER-79).
//! - `xtask web-storage`, the pre-merge step, runs the tests in `ci/web-storage-targets.ron`
//!   and, one process a test, the tests a change reaches (VER-51,
//!   `reviews/ver51-design-ruling.md`): every test of the 19 crates whose body the diff against
//!   `merge-base(--base, HEAD)` touches or whose file it adds, and up to [`INDIRECT_MAX`] tests
//!   that name a changed test helper. Check 1 fails on a pair one of them creates that the
//!   targets do not, naming the pair, the test and the entry `--update` adds. Check 2 reads the
//!   pipeline labels on the diff's added non-test lines of the 19 crates and `euc_rhi` (desc
//!   literals, [`scan::LABEL_HELPERS`] and each file's own helpers, the crate's `&str` consts,
//!   `format!` prefixes) and fails on one no pair of the run carries.
//! - `--update` adds, for each pair check 1 would report, the cheapest changed test;
//!   `--full --update` keeps the entries, drops only those that no longer contribute and adds
//!   the cheapest for missing pairs. Both write the file and its header.
//! - Pipelines labelled `test.*` are a test's own: outside the cover, check 1 and the
//!   allow-list, and no non-test code of a crate that can make a pipeline may hold a `"test.`
//!   literal. An unlabelled pipeline is logged as `<unlabelled>` and fails.
//! - `--native` runs either without the profile, for the profile-only comparison.
//!
//! Both read the test binaries `cargo test --workspace` builds, so after ci's test step nothing
//! compiles. The pre-merge step asks cargo only for the programs it runs ([`selection`], VER-78):
//! where they were deleted to free disk, it links those again and not the workspace's 1,200.
//! First the step checks the source (`scan`, `reviews/p4w-pr914-review.md`):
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

mod changed;
mod parts;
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
/// VER-51 condition 3: tests reached only through a changed helper run up to this many; above
/// it none of them run and they are listed (`--full` covers them). Directly changed tests are
/// never capped.
pub const INDIRECT_MAX: usize = 40;
/// VER-51 condition 6: pipelines a test makes for itself. They are outside the cover, the
/// allow-list and check 1, and no non-test code may hold a literal starting with it.
pub const TEST_PREFIX: &str = "test.";
/// VER-51 condition 7: how a pipeline with an empty label is logged.
pub const UNLABELLED: &str = "<unlabelled>";
/// Whether an unlabelled pipeline fails the step (condition 7) or is a warning, under the WP the
/// landing `--full` filed for the ones it found.
const UNLABELLED_FAILS: bool = true;
/// The base `--base` defaults to.
pub const DEFAULT_BASE: &str = "origin/main";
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

/// A test fixture's pipeline (condition 6).
pub fn is_test_label(label: &str) -> bool {
    label.starts_with(TEST_PREFIX)
}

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
    if words.len() < 5 {
        return None;
    }
    let (label, fields) = words.split_at(words.len() - 5);
    let field = |at: usize, key: &str| fields[at].strip_prefix(key).map(str::to_string);
    let count = |at: usize, key: &str| field(at, key)?.parse::<u32>().ok();
    Some(Logged {
        // Condition 7: an empty label is logged, never dropped.
        label: if label.is_empty() {
            UNLABELLED.to_string()
        } else {
            label.join(" ")
        },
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
    let wanted = |pair: &Pair| !exempt.contains(&pair.0) && !is_test_label(&pair.0);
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
    /// VER-51 condition 5: labels the profile never creates (a feature WebGPU lacks, a desc the
    /// pipeline cache dedups), which check 2 accepts. `--full` fails on one it sees.
    #[serde(default)]
    pub profile_absent: Vec<Exempt>,
    pub tests: Vec<TestId>,
}

impl Targets {
    pub fn parse(text: &str) -> Result<Targets, String> {
        ron::from_str(text).map_err(|err| format!("{TARGETS}: {err}"))
    }

    /// The (package, target) pairs that hold a target test.
    fn programs(&self) -> BTreeSet<(String, String)> {
        self.tests
            .iter()
            .map(|test| (test.package.clone(), test.target.clone()))
            .collect()
    }

    pub fn exempt_labels(&self) -> BTreeSet<String> {
        self.exempt.iter().map(|e| e.label.clone()).collect()
    }

    pub fn absent_labels(&self) -> BTreeSet<String> {
        self.profile_absent
            .iter()
            .map(|e| e.label.clone())
            .collect()
    }

    pub fn exempt_crates(&self) -> BTreeMap<String, String> {
        self.exempt_crates
            .iter()
            .map(|e| (e.name.clone(), e.reason.clone()))
            .collect()
    }
}

/// What wrote a targets file (VER-51 condition 10).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Header {
    /// `--full`, `--update` or `--full --update`.
    pub run: String,
    /// HEAD's commit.
    pub commit: String,
    /// When the tree under `engine/` held changes other than the targets file.
    pub dirty: bool,
    pub log: Option<String>,
    /// Tests run, and the pairs (less `test.*`) they created.
    pub tests_run: usize,
    pub pair_count: usize,
}

/// The targets file for `entries`, each test with a comment of what it took and the pairs
/// (less `test.*`) it created in `runs`.
pub fn write_targets(
    entries: &[TestId],
    runs: &[TestRun],
    kept: &Targets,
    features: &BTreeSet<String>,
    header: &Header,
) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "// VER-42: the tests the pre-merge `web storage` step runs under the WebGPU profile, {} of\n\
         // them. Written by `cargo run -p xtask -- web-storage {}` at {}{}\n\
         // {}: {} tests run alone, {} (label, layout signature) pipelines other than `test.*`.\n\
         // Change it only with `web-storage --update` or `--full --update`. A qa-lead path\n\
         // (reviews/p4w-ver42-budget-ruling.md, reviews/ver51-design-ruling.md).",
        entries.len(),
        header.run,
        &header.commit[..header.commit.len().min(9)],
        if header.dirty {
            " with uncommitted changes"
        } else {
            ""
        },
        header
            .log
            .as_ref()
            .map(|log| format!("(log {log})"))
            .unwrap_or_else(|| "(no log named)".to_string()),
        header.tests_run,
        header.pair_count,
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
    out.push_str(
        "    ],\n    // VER-51 condition 5: labels the WebGPU profile never creates.\n    profile_absent: [\n",
    );
    for e in &kept.profile_absent {
        let _ = writeln!(
            out,
            "        (label: {:?}, reason: {:?}),",
            e.label, e.reason
        );
    }
    out.push_str("    ],\n    tests: [\n");
    for test in entries {
        let run = runs.iter().find(|run| &run.test == test);
        let made: Vec<&Pair> = run
            .map(|run| run.pairs.iter().filter(|p| !is_test_label(&p.0)).collect())
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "        // {}: {}, {} pipelines: {}",
            test.invocation(),
            run.map_or("not run".to_string(), |run| format!(
                "{:.1}s",
                run.time.as_secs_f64()
            )),
            made.len(),
            made.iter()
                .map(|(label, sig)| format!("{label}#{}", &sig[..sig.len().min(6)]))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let _ = writeln!(
            out,
            "        (package: {:?}, target: {:?}, name: {:?}),",
            test.package, test.target, test.name
        );
    }
    out.push_str("    ],\n)\n");
    out
}

/// The cheapest of `runs` (by time, then name) that creates `pair`.
fn cheapest<'a>(runs: impl Iterator<Item = &'a TestRun>, pair: &Pair) -> Option<&'a TestRun> {
    runs.filter(|run| run.pairs.contains(pair))
        .min_by(|a, b| a.time.cmp(&b.time).then_with(|| a.test.cmp(&b.test)))
}

/// What an update did to the entries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Updated {
    pub entries: Vec<TestId>,
    pub added: Vec<(TestId, Vec<Pair>)>,
    pub dropped: Vec<TestId>,
    pub gone: Vec<TestId>,
}

/// VER-51 condition 8, `--update`: the current entries, plus, for each pair (less `test.*` and
/// exempt labels) a changed test creates and no entry does, the cheapest changed test that
/// creates it. Never drops an entry. `runs` holds the entries' and the changed tests' per-test
/// runs.
pub fn update_add_only(targets: &Targets, runs: &[TestRun], changed: &BTreeSet<TestId>) -> Updated {
    let exempt = targets.exempt_labels();
    let mut entries = targets.tests.clone();
    let mut made: BTreeSet<&Pair> = runs
        .iter()
        .filter(|run| entries.contains(&run.test))
        .flat_map(|run| run.pairs.iter())
        .collect();
    let mut added: Vec<(TestId, Vec<Pair>)> = Vec::new();
    let wanted: BTreeSet<&Pair> = runs
        .iter()
        .filter(|run| changed.contains(&run.test))
        .flat_map(|run| run.pairs.iter())
        .filter(|p| !is_test_label(&p.0) && !exempt.contains(&p.0))
        .collect();
    for pair in wanted {
        if made.contains(pair) {
            continue;
        }
        let Some(run) = cheapest(runs.iter().filter(|r| changed.contains(&r.test)), pair) else {
            continue;
        };
        let new: Vec<Pair> = run
            .pairs
            .iter()
            .filter(|p| !made.contains(p) && !is_test_label(&p.0) && !exempt.contains(&p.0))
            .cloned()
            .collect();
        made.extend(run.pairs.iter());
        entries.push(run.test.clone());
        added.push((run.test.clone(), new));
    }
    Updated {
        entries,
        added,
        ..Updated::default()
    }
}

/// VER-51 condition 9, `--full --update`: keep the current entries in file order, less any whose
/// test no longer exists; drop, going from the last entry to the first, an entry when every
/// needed pair it creates is created by the other kept entries; then add, pair by pair in
/// order, the cheapest test for each pair still missing. `runs` is a full run. Running it again
/// on its own output and the same runs changes nothing.
pub fn update_full(targets: &Targets, runs: &[TestRun]) -> Updated {
    let exempt = targets.exempt_labels();
    let needed = |pair: &Pair| !is_test_label(&pair.0) && !exempt.contains(&pair.0);
    let by_test: BTreeMap<&TestId, &TestRun> = runs.iter().map(|run| (&run.test, run)).collect();
    let mut updated = Updated::default();
    let mut kept: Vec<TestId> = Vec::new();
    for test in &targets.tests {
        if by_test.contains_key(test) {
            if !kept.contains(test) {
                kept.push(test.clone());
            }
        } else {
            updated.gone.push(test.clone());
        }
    }
    let pairs_of = |test: &TestId| -> BTreeSet<&Pair> {
        by_test
            .get(test)
            .map(|run| run.pairs.iter().filter(|p| needed(p)).collect())
            .unwrap_or_default()
    };
    let mut keep = vec![true; kept.len()];
    for index in (0..kept.len()).rev() {
        let others: BTreeSet<&Pair> = kept
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index && keep[*other])
            .flat_map(|(_, test)| pairs_of(test))
            .collect();
        if pairs_of(&kept[index])
            .iter()
            .all(|pair| others.contains(pair))
        {
            keep[index] = false;
            updated.dropped.push(kept[index].clone());
        }
    }
    let mut entries: Vec<TestId> = kept
        .into_iter()
        .zip(keep)
        .filter_map(|(test, keep)| keep.then_some(test))
        .collect();
    let mut made: BTreeSet<&Pair> = entries.iter().flat_map(&pairs_of).collect();
    let all: BTreeSet<&Pair> = runs
        .iter()
        .flat_map(|run| run.pairs.iter())
        .filter(|p| needed(p))
        .collect();
    for pair in all {
        if made.contains(pair) {
            continue;
        }
        let Some(run) = cheapest(runs.iter(), pair) else {
            continue;
        };
        let new: Vec<Pair> = pairs_of(&run.test)
            .into_iter()
            .filter(|p| !made.contains(p))
            .cloned()
            .collect();
        made.extend(pairs_of(&run.test));
        entries.push(run.test.clone());
        updated.added.push((run.test.clone(), new));
    }
    updated.entries = entries;
    updated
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
        .filter(|pair| !exempt.contains(&pair.0) && !is_test_label(&pair.0))
        .filter(|pair| !covered.contains(pair))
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

/// `path` relative to the engine root, however either is spelled (`xtask/..` or canonical).
fn shown(root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(root).map(Path::to_path_buf).or_else(|_| {
        let canonical = path.canonicalize().map_err(|_| ())?;
        let root = root.canonicalize().map_err(|_| ())?;
        canonical
            .strip_prefix(&root)
            .map(Path::to_path_buf)
            .map_err(|_| ())
    });
    relative
        .unwrap_or_else(|_| path.to_path_buf())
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

/// The workspace's packages as `cargo metadata` has them, each with the features a build of the whole
/// workspace turns on in it, whoever asks for them, under [`FEATURES_ON`].
fn metadata(cargo: &OsStr, root: &Path) -> Result<serde_json::Value, String> {
    let ask = |args: &[&str]| {
        let output = Command::new(cargo)
            .args(args)
            .current_dir(root)
            .stderr(Stdio::inherit())
            .output()
            .map_err(|err| format!("web-storage: cargo {}: {err}", args[0]))?;
        if !output.status.success() {
            return Err(format!("web-storage: cargo {} failed", args[0]));
        }
        Ok(output.stdout)
    };
    let version = ask(&["-vV"])?;
    let version = String::from_utf8_lossy(&version);
    let host = (version.lines())
        .find_map(|line| line.strip_prefix("host: "))
        .ok_or("web-storage: cargo -vV names no host")?;
    let out = ask(&[
        "metadata",
        "--format-version",
        "1",
        "--filter-platform",
        host,
    ])?;
    let all: serde_json::Value = serde_json::from_slice(&out)
        .map_err(|err| format!("web-storage: cargo metadata: {err}"))?;
    Ok(with_features(all))
}

/// Where [`with_features`] puts a package's features.
const FEATURES_ON: &str = "features_on";

/// `cargo metadata`'s output cut to the workspace's packages, with each one's resolved features.
fn with_features(mut all: serde_json::Value) -> serde_json::Value {
    let members = all["workspace_members"].take();
    let members = members.as_array().map_or(&[][..], Vec::as_slice);
    let mut on: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    for node in all["resolve"]["nodes"].as_array_mut().into_iter().flatten() {
        if let Some(id) = node["id"].as_str().map(str::to_string) {
            on.insert(id, node["features"].take());
        }
    }
    let packages = match all["packages"].take() {
        serde_json::Value::Array(packages) => packages,
        _ => Vec::new(),
    };
    let packages: Vec<serde_json::Value> = packages
        .into_iter()
        .filter(|package| members.contains(&package["id"]))
        .map(|mut package| {
            let features = package["id"].as_str().and_then(|id| on.remove(id));
            package[FEATURES_ON] = features.unwrap_or_default();
            package
        })
        .collect();
    serde_json::json!({ "packages": packages })
}

/// VER-51 condition 6: a string literal starting `test.` in the non-test code (outside test code
/// and the test-only features, as N1 reads it) of `euc_rhi`, a workspace crate with a normal
/// dependency on it, or one of [`CRATES`] (review N3: `euc_vfx_canvas` reaches the RHI only
/// through `euc_renderer`). Such code could name an engine pipeline `test.*`, which the cover
/// ignores.
pub fn check_test_literals(root: &Path, packages: &[scan::Package]) -> Vec<String> {
    // Package directories come from cargo, canonical.
    let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let root = canonical.as_path();
    let mut found = Vec::new();
    for package in packages.iter().filter(|p| {
        p.name == "euc_rhi"
            || p.normal_deps.contains("euc_rhi")
            || CRATES.contains(&p.name.as_str())
    }) {
        for source in scan::read_crate(&package.dir) {
            let test = |line: usize| source.test.get(line - 1).copied().unwrap_or(false);
            for (line, literal) in changed::test_prefix_literals(&source.text, |l| !test(l)) {
                found.push(format!(
                    "{}:{line}: \"{literal}\"",
                    shown(root, &source.path)
                ));
            }
        }
    }
    found
}

/// The source checks, before anything runs. Returns what failed.
fn source_checks(
    root: &Path,
    targets: &Targets,
    packages: &[scan::Package],
    full: bool,
) -> Vec<String> {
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
    let unknown =
        scan::unknown_renderer_crates(packages, CRATES, &targets.exempt_crates(), scan::read_crate);
    let literals = check_test_literals(root, packages);
    if !literals.is_empty() {
        problems.push(format!(
            "non-test code of a crate that can make a pipeline holds a literal starting \
             `{TEST_PREFIX}`, the prefix of test-only pipelines the step ignores; rename it \
             (VER-51 condition 6):\n  {}",
            literals.join("\n  ")
        ));
    }
    if !unknown.is_empty() {
        problems.push(format!(
            "{} depend on euc_renderer and their tests make a device, but the step does not run \
             them: add them to CRATES (xtask/src/web_storage.rs) and run --full, or exempt them \
             in {TARGETS} with a reason (G1)",
            unknown.join(", ")
        ));
    }
    if let Some(problem) = check_listed_helpers(root) {
        problems.push(problem);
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
    /// The ref the change is diffed against (its merge-base with HEAD); [`DEFAULT_BASE`] when
    /// not given.
    pub base: Option<String>,
    /// Rewrite the targets file: add-only, or with `--full` keep, drop and add (conditions 8, 9).
    pub update: bool,
    /// The run's log, named in the targets file's header; `--full --update` needs it.
    pub log: Option<String>,
    /// `--full` a crate at a time, writing each one's part to this directory ([`parts`]).
    pub part: Option<PathBuf>,
    /// The crates `--part` runs; all when empty.
    pub crates: Vec<String>,
    /// `--full` from the parts in this directory.
    pub join: Option<PathBuf>,
    /// Tests that failed and then passed at the parts' commit and whose failure is filed: `--join`
    /// takes them, and says so.
    pub filed: Vec<String>,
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
                "--base" => parsed.base = Some(args.next().ok_or("--base needs a ref")?),
                "--update" => parsed.update = true,
                "--log" => parsed.log = Some(args.next().ok_or("--log needs a file")?),
                "--part" => {
                    parsed.part = Some(PathBuf::from(
                        args.next().ok_or("--part needs a directory")?,
                    ))
                }
                "--join" => {
                    parsed.join = Some(PathBuf::from(
                        args.next().ok_or("--join needs a directory")?,
                    ))
                }
                "--filed" => {
                    let list = args
                        .next()
                        .ok_or("--filed needs tests, with commas between")?;
                    parsed.filed = list.split(',').map(str::to_string).collect();
                }
                "--crates" => {
                    let list = args
                        .next()
                        .ok_or("--crates needs names, with commas between")?;
                    parsed.crates = list.split(',').map(str::to_string).collect();
                }
                other => return Err(format!("web-storage: unknown argument {other}")),
            }
        }
        let parts = parsed.part.is_some() || parsed.join.is_some();
        if parts && !parsed.full {
            return Err("web-storage: --part and --join are of a --full run".into());
        }
        if parsed.part.is_some() && (parsed.join.is_some() || parsed.update || parsed.out.is_some())
        {
            return Err(
                "web-storage: --part only runs tests; give --update and --out to --join".into(),
            );
        }
        if !parsed.crates.is_empty() && parsed.part.is_none() {
            return Err("web-storage: --crates goes with --part".into());
        }
        if !parsed.filed.is_empty() && parsed.join.is_none() {
            return Err("web-storage: --filed goes with --join".into());
        }
        if let Some(name) = parsed.crates.iter().find(|n| !CRATES.contains(&n.as_str())) {
            return Err(format!(
                "web-storage: {name} is not one of the step's crates"
            ));
        }
        if parsed.full && parsed.update && parsed.log.is_none() {
            return Err("web-storage: --full --update needs --log <the run's log>".into());
        }
        if parsed.update && parsed.native {
            return Err("web-storage: --update runs under the profile; drop --native".into());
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

/// The features a build of the whole workspace turns on in `package`, of [`metadata`].
fn features_on(package: &serde_json::Value) -> BTreeSet<&str> {
    let on = package[FEATURES_ON].as_array().into_iter().flatten();
    on.filter_map(|feature| feature.as_str()).collect()
}

/// The `cargo test --workspace` arguments that build the `wanted` (package, target) pairs and as
/// little else as cargo allows, or the test name that cannot be asked for (VER-78).
///
/// Cargo unifies features over the packages it is given, so `-p` would compile the engine again
/// with other features: the whole workspace stays selected, and the names narrow it. A name takes
/// in every crate's test target of that name, and cargo refuses one whose required features are
/// off in any of them. `--lib` takes in every crate's unit tests.
fn selection(
    metadata: &serde_json::Value,
    wanted: &BTreeSet<(String, String)>,
) -> Result<Vec<String>, String> {
    // Each test name: the packages with a target of that name, and whether each can be built.
    let mut named: BTreeMap<&str, Vec<(&str, bool)>> = BTreeMap::new();
    for package in metadata["packages"].as_array().into_iter().flatten() {
        let on = features_on(package);
        for target in package["targets"].as_array().into_iter().flatten() {
            let is_test = target["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "test"));
            let (Some(owner), Some(name)) = (package["name"].as_str(), target["name"].as_str())
            else {
                continue;
            };
            if is_test {
                let builds = target["required-features"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .all(|f| f.as_str().is_some_and(|f| on.contains(f)));
                named.entry(name).or_default().push((owner, builds));
            }
        }
    }
    let mut lib = false;
    let mut names = BTreeSet::new();
    for (package, target) in wanted {
        let Some(name) = target.strip_prefix("test:") else {
            lib = true;
            continue;
        };
        // A target the package does not have is left to the caller, which finds no binary for it.
        let owners = named.get(name).map_or(&[][..], Vec::as_slice);
        if !owners.iter().any(|(owner, _)| owner == package) {
            continue;
        }
        if owners.iter().any(|(_, builds)| !builds) {
            return Err(name.to_string());
        }
        names.insert(name);
    }
    let mut args: Vec<String> = names
        .into_iter()
        .flat_map(|name| ["--test".to_string(), name.to_string()])
        .collect();
    if lib || args.is_empty() {
        args.push("--lib".into());
    }
    Ok(args)
}

/// The (package, target) pairs of [`CRATES`]' unit and integration tests that
/// `cargo test --workspace` builds.
fn test_programs(metadata: &serde_json::Value) -> BTreeSet<(String, String)> {
    let mut programs = BTreeSet::new();
    for package in metadata["packages"].as_array().into_iter().flatten() {
        let Some(name) = package["name"].as_str().filter(|n| CRATES.contains(n)) else {
            continue;
        };
        let on = features_on(package);
        programs.insert((name.to_string(), "lib".to_string()));
        for target in package["targets"].as_array().into_iter().flatten() {
            let is_test = (target["kind"].as_array())
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "test"));
            let builds = (target["required-features"].as_array().into_iter().flatten())
                .all(|f| f.as_str().is_some_and(|f| on.contains(f)));
            if let Some(target) = target["name"].as_str().filter(|_| is_test && builds) {
                programs.insert((name.to_string(), format!("test:{target}")));
            }
        }
    }
    programs
}

/// Builds the workspace's test binaries as ci's test step does (nothing compiles after it), only
/// those `select` asks for when it names any, and returns those of [`CRATES`]' lib and
/// integration-test targets.
fn build(cargo: &OsStr, root: &Path, select: &[String]) -> Result<Vec<Binary>, String> {
    let output = Command::new(cargo)
        .args([
            "test",
            "--workspace",
            "--no-run",
            "--message-format=json-render-diagnostics",
        ])
        .args(select)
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
#[derive(Debug)]
struct Ran {
    time: Duration,
    logged: Vec<Logged>,
    counted: bool,
    profiled: bool,
    /// The harness's line on the adapter, if the process made a device.
    adapter: Option<String>,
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
        adapter: adapter.map(str::to_string),
        failed,
    })
}

/// [`run_tests`], with a line for the log.
fn run_and_say(binary: &Binary, names: &[String], native: bool) -> Result<Ran, String> {
    let ran = run_tests(binary, names, native)?;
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
    Ok(ran)
}

/// Every test of `binaries`, in their order.
fn every_test(binaries: &[Binary]) -> Result<Vec<(Binary, TestId)>, String> {
    let mut tests = Vec::new();
    for binary in binaries {
        for name in list(binary)? {
            let id = TestId {
                package: binary.package.clone(),
                target: binary.target.clone(),
                name,
            };
            tests.push((binary.clone(), id));
        }
    }
    Ok(tests)
}

/// `--full --part`: the tests of each crate asked for that has no good part in `dir` yet (VER-79).
fn run_parts(
    root: &Path,
    dir: &Path,
    binaries: &[Binary],
    commit: &str,
    args: &Args,
) -> Result<String, String> {
    let native = args.native;
    let asked = |package: &str| args.crates.is_empty() || args.crates.iter().any(|c| c == package);
    let (mut ran, mut kept, mut failed) = (0, 0, Vec::new());
    for package in CRATES.iter().filter(|package| asked(package)) {
        // What failed at this commit stays in the part, whatever a later try does.
        let mut failed_before = BTreeSet::new();
        if let Some(old) = parts::Part::read(dir, package)? {
            let same = old.commit == commit && old.native == native;
            if same && old.failures() == 0 {
                println!("web-storage: {package} has its part");
                kept += 1;
                continue;
            }
            if same {
                failed_before = old.failed_so_far();
            }
            println!(
                "web-storage: {package}'s part is made again: it is of {}{}, with {} failed tests",
                old.commit,
                if old.native { ", native" } else { "" },
                old.failures()
            );
        }
        let of_crate: Vec<Binary> = binaries
            .iter()
            .filter(|b| b.package == *package)
            .cloned()
            .collect();
        let tests = every_test(&of_crate)?;
        println!("web-storage: {package}, {} tests", tests.len());
        let started = Instant::now();
        let results = parallel(tests.clone(), move |(binary, test)| {
            run_and_say(&binary, &[test.name], native)
        });
        let mut part = parts::Part {
            package: package.to_string(),
            commit: commit.to_string(),
            native,
            secs: started.elapsed().as_secs_f64(),
            failed_before,
            tests: Vec::new(),
        };
        for ((_, test), result) in tests.iter().zip(results) {
            let result = result?;
            if let Some(tail) = &result.failed {
                failed.push(format!("{}:\n{tail}", test.invocation()));
            }
            part.tests.push(parts::PartTest::new(test, &result));
        }
        still_at(root, commit, &format!("{package}'s tests"))?;
        let path = part.write(dir)?;
        println!(
            "web-storage: {package} in {:.0}s, written to {}",
            part.secs,
            path.display()
        );
        ran += 1;
    }
    if failed.is_empty() {
        Ok(format!(
            "web-storage ok (--part): {ran} crates run and {kept} kept in {}; `--full --join` \
             checks them once all {} are there",
            dir.display(),
            CRATES.len()
        ))
    } else {
        Err(format!(
            "web-storage: {} tests failed:\n{}",
            failed.len(),
            failed.join("\n\n")
        ))
    }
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

// ---------- VER-51: what a change touches ----------

/// The crates check 2 scans: [`CRATES`] and `euc_rhi`.
fn scanned_crates() -> impl Iterator<Item = &'static str> {
    CRATES.iter().copied().chain(["euc_rhi"])
}

/// The helpers of [`scan::LABEL_HELPERS`], with their files under `root`.
fn listed_helpers(root: &Path) -> Vec<changed::Helper> {
    scan::LABEL_HELPERS
        .iter()
        .map(|(file, name, index)| changed::Helper {
            file: root.join(file),
            name: name.to_string(),
            index: *index,
        })
        .collect()
}

/// Condition 4a, checked by the step itself (review C5): [`scan::LABEL_HELPERS`] is exactly the
/// helpers other files call, so the change that adds one fails its own step.
fn check_listed_helpers(root: &Path) -> Option<String> {
    let sources: Vec<scan::Source> = scanned_sources(root).into_values().flatten().collect();
    let found = changed::helpers(&sources);
    let mut listed = listed_helpers(root);
    listed.sort();
    if found == listed {
        return None;
    }
    let rows: Vec<String> = found
        .iter()
        .map(|h| {
            format!(
                "(\"{}\", \"{}\", {})",
                shown(root, &h.file),
                h.name,
                h.index
            )
        })
        .collect();
    Some(format!(
        "a label helper other files call is not listed, or a listed one no longer is (VER-51 \
         condition 4a): set scan::LABEL_HELPERS to [{}]",
        rows.join(", ")
    ))
}

/// The tests a change reaches, as the step runs them.
#[derive(Clone, Debug, Default)]
struct Change {
    diff: changed::Diff,
    /// Condition 2's tests and the condition 3 tests under the cap.
    run: BTreeSet<TestId>,
    direct: usize,
    indirect: usize,
    /// Over [`INDIRECT_MAX`]: how many and through which helpers, none of them run.
    capped: Option<(usize, BTreeSet<String>)>,
    /// The tests reached only through helpers, as `test (through helper)` (review N2).
    through: Vec<String>,
    /// Reached tests already targets, which run in the targets' run (review N1).
    already: usize,
    /// Reached test functions that map to no listed test of a built binary (review N2).
    unmapped: Vec<String>,
}

/// The module path a file's items sit under in its test binary: `a::b::` for `src/a/b.rs` or
/// `tests/t/a/b.rs`, empty for a crate or test root.
fn module_prefix(rel: &[String]) -> String {
    let mut parts: Vec<String> = rel.to_vec();
    if let Some(last) = parts.last_mut() {
        *last = last.trim_end_matches(".rs").to_string();
    }
    if matches!(
        parts.last().map(String::as_str),
        Some("mod" | "lib" | "main")
    ) {
        parts.pop();
    }
    parts.iter().map(|p| format!("{p}::")).collect()
}

/// The target a test function's file belongs to (`lib` or `test:<name>`) and the module path its
/// tests sit under there, or `None` for a file of neither (a binary's).
fn target_of(dir: &Path, file: &Path) -> Option<(String, String)> {
    let rel: Vec<String> = file
        .strip_prefix(dir)
        .unwrap_or(file)
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    match rel.first().map(String::as_str) {
        Some("tests") if rel.len() == 2 => Some((
            format!("test:{}", rel[1].trim_end_matches(".rs")),
            String::new(),
        )),
        Some("tests") if rel.len() > 2 => {
            Some((format!("test:{}", rel[1]), module_prefix(&rel[2..])))
        }
        Some("src") if rel.get(1).map(String::as_str) != Some("bin") => {
            Some(("lib".to_string(), module_prefix(&rel[1..])))
        }
        _ => None,
    }
}

/// The binary test names a test function is listed as.
fn test_ids(
    krate: &str,
    dir: &Path,
    test: &changed::TestFn,
    binaries: &[Binary],
    listed: &mut BTreeMap<(String, String), Vec<String>>,
) -> Result<Vec<TestId>, String> {
    let Some((target, prefix)) = target_of(dir, &test.file) else {
        return Ok(Vec::new());
    };
    let Some(binary) = binaries
        .iter()
        .find(|b| b.package == krate && b.target == target)
    else {
        return Ok(Vec::new());
    };
    let key = (binary.package.clone(), binary.target.clone());
    if !listed.contains_key(&key) {
        listed.insert(key.clone(), list(binary)?);
    }
    let names = &listed[&key];
    let tail = format!("::{}", test.name);
    let matching: Vec<&String> = names
        .iter()
        .filter(|n| **n == test.name || n.ends_with(&tail))
        .collect();
    let under: Vec<&String> = matching
        .iter()
        .copied()
        .filter(|n| n.starts_with(&prefix))
        .collect();
    let chosen = if under.is_empty() { matching } else { under };
    Ok(chosen
        .into_iter()
        .map(|name| TestId {
            package: binary.package.clone(),
            target: binary.target.clone(),
            name: name.clone(),
        })
        .collect())
}

/// The test functions a change reaches, read from the sources alone, so the step knows which
/// programs it needs before it builds any.
struct Touched {
    diff: changed::Diff,
    dirs: BTreeMap<String, PathBuf>,
    /// The tests the diff touches, with their crates.
    direct: Vec<(String, changed::TestFn)>,
    /// The tests reached through a changed helper, with their crates and the helper.
    indirect: Vec<(String, changed::TestFn, String)>,
}

impl Touched {
    /// The (package, target) pairs that hold a reached test.
    fn programs(&self) -> BTreeSet<(String, String)> {
        self.direct
            .iter()
            .map(|(krate, test)| (krate, test))
            .chain(self.indirect.iter().map(|(krate, test, _)| (krate, test)))
            .filter_map(|(krate, test)| {
                let (target, _) = target_of(self.dirs.get(krate)?, &test.file)?;
                Some((krate.clone(), target))
            })
            .collect()
    }
}

/// Conditions 1 to 3 over the sources: the diff against `base` and the test functions it reaches.
fn touched(root: &Path, base: &str) -> Result<Touched, String> {
    let dirs = crate_dirs(root);
    let paths: Vec<PathBuf> = scanned_crates()
        .filter_map(|name| dirs.get(name))
        .map(|dir| dir.strip_prefix(root).unwrap_or(dir).to_path_buf())
        .collect();
    let diff = changed::Diff::read(root, base, &paths)?;
    let sources: BTreeMap<&str, Vec<scan::Source>> = CRATES
        .iter()
        .filter_map(|name| Some((*name, scan::read_crate(dirs.get(*name)?))))
        .collect();
    let mut direct = Vec::new();
    let mut indirect = Vec::new();
    for (krate, own) in &sources {
        if !own.iter().any(|s| diff.added_lines.contains_key(&s.path)) {
            continue;
        }
        let others: Vec<scan::Source> = sources
            .iter()
            .filter(|(other, _)| other != &krate)
            .flat_map(|(_, s)| s.iter().cloned())
            .collect();
        let reached = changed::reached(own, &others, &diff);
        direct.extend(reached.direct.into_iter().map(|t| (krate.to_string(), t)));
        for (test, helper) in reached.indirect {
            let krate_of = sources
                .iter()
                .find(|(_, s)| s.iter().any(|s| s.path == test.file))
                .map_or(*krate, |(k, _)| *k);
            indirect.push((krate_of.to_string(), test, helper));
        }
    }
    Ok(Touched {
        diff,
        dirs,
        direct,
        indirect,
    })
}

/// The reached test functions as the tests of the built binaries.
fn change(
    root: &Path,
    touched: Touched,
    binaries: &[Binary],
    targets: &BTreeSet<TestId>,
) -> Result<Change, String> {
    let dirs = &touched.dirs;
    let mut listed = BTreeMap::new();
    let mut direct = BTreeSet::new();
    let mut indirect: BTreeMap<TestId, String> = BTreeMap::new();
    let mut unmapped = Vec::new();
    for (krate, test) in &touched.direct {
        let ids = test_ids(krate, &dirs[krate], test, binaries, &mut listed)?;
        if ids.is_empty() {
            unmapped.push(format!("{} in {}", test.name, shown(root, &test.file)));
        }
        direct.extend(ids);
    }
    for (krate, test, helper) in &touched.indirect {
        let ids = test_ids(krate, &dirs[krate], test, binaries, &mut listed)?;
        if ids.is_empty() {
            unmapped.push(format!("{} in {}", test.name, shown(root, &test.file)));
        }
        for id in ids {
            indirect.entry(id).or_insert_with(|| helper.clone());
        }
    }
    indirect.retain(|id, _| !direct.contains(id));
    // A target already runs in the targets' run, so it does not count toward the cap (N1).
    let before = indirect.len();
    indirect.retain(|id, _| !targets.contains(id));
    let already = before - indirect.len() + direct.iter().filter(|id| targets.contains(id)).count();
    let through = indirect
        .iter()
        .map(|(id, helper)| {
            format!(
                "{} {} {} (through {helper})",
                id.package, id.target, id.name
            )
        })
        .collect();
    unmapped.sort();
    unmapped.dedup();
    let mut run = direct.clone();
    let capped = if indirect.len() > INDIRECT_MAX {
        Some((indirect.len(), indirect.values().cloned().collect()))
    } else {
        run.extend(indirect.keys().cloned());
        None
    };
    Ok(Change {
        diff: touched.diff,
        direct: direct.len(),
        indirect: indirect.len(),
        run,
        capped,
        through,
        already,
        unmapped,
    })
}

/// Check 2's findings.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Scanned {
    pub failures: Vec<String>,
    pub notes: Vec<String>,
}

/// VER-51 condition 4: the label sites on the added lines of the non-test code of `sources`
/// (by crate), against the labels `seen` in this run and the `absent` ones.
pub fn check_labels(
    root: &Path,
    sources: &BTreeMap<String, Vec<scan::Source>>,
    helpers: &[changed::Helper],
    diff: &changed::Diff,
    seen: &BTreeSet<String>,
    absent: &BTreeSet<String>,
) -> Scanned {
    let mut out = Scanned::default();
    let known = |label: &str| seen.contains(label) || absent.contains(label);
    for crate_sources in sources.values() {
        let mut consts = BTreeMap::new();
        let mut changed_consts = BTreeSet::new();
        for source in crate_sources {
            let defs = changed::str_consts(&source.text);
            if let Some(lines) = diff.lines(&source.path) {
                for (index, line) in source.text.lines().enumerate() {
                    if !lines.contains(&(index + 1)) {
                        continue;
                    }
                    for name in defs.keys() {
                        if line.contains(&format!("const {name}:"))
                            || line.contains(&format!("static {name}:"))
                        {
                            changed_consts.insert(name.clone());
                        }
                    }
                }
            }
            consts.extend(defs);
        }
        for source in crate_sources {
            let lines = diff.lines(&source.path);
            let sites =
                changed::label_sites(&source.text, &changed::applicable(source, helpers), &consts);
            for site in sites {
                if source.test.get(site.line - 1).copied().unwrap_or(false) {
                    continue;
                }
                let added = lines.is_some_and(|l| l.contains(&site.line))
                    || changed_consts.contains(site.raw.rsplit("::").next().unwrap_or(""));
                if !added {
                    continue;
                }
                let at = format!("{}:{}", shown(root, &source.path), site.line);
                match &site.expr {
                    changed::LabelExpr::Literal(label) if is_test_label(label) => {}
                    changed::LabelExpr::Literal(label) if !known(label) => {
                        out.failures.push(format!(
                            "{at}: no test this step ran creates the pipeline {label:?}; add a \
                             test that creates it, or run `web-storage --full --update`"
                        ))
                    }
                    changed::LabelExpr::Prefix(prefix)
                        if !seen
                            .iter()
                            .chain(absent)
                            .any(|l| l.starts_with(prefix.as_str())) =>
                    {
                        out.failures.push(format!(
                            "{at}: no test this step ran creates a pipeline whose label starts \
                             {prefix:?}; add a test that creates it, or run `web-storage --full \
                             --update`"
                        ))
                    }
                    changed::LabelExpr::Dynamic(expr) => out.notes.push(format!(
                        "{at}: a pipeline label the scan cannot read ({}); `--full` sees it",
                        expr.split_whitespace().collect::<Vec<_>>().join(" ")
                    )),
                    _ => {}
                }
            }
        }
    }
    out
}

/// Condition 4e: over the whole tree, the labels (less `test.*`) `found` that no literal or
/// prefix site accounts for, and the literal labels no test creates.
pub fn audit_labels(
    sources: &BTreeMap<String, Vec<scan::Source>>,
    helpers: &[changed::Helper],
    found: &BTreeSet<String>,
    absent: &BTreeSet<String>,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut literals = BTreeSet::new();
    let mut prefixes = BTreeSet::new();
    for crate_sources in sources.values() {
        let mut consts = BTreeMap::new();
        for source in crate_sources {
            consts.extend(changed::str_consts(&source.text));
        }
        for source in crate_sources {
            for site in
                changed::label_sites(&source.text, &changed::applicable(source, helpers), &consts)
            {
                if source.test.get(site.line - 1).copied().unwrap_or(false) {
                    continue;
                }
                match site.expr {
                    changed::LabelExpr::Literal(l) => {
                        literals.insert(l);
                    }
                    changed::LabelExpr::Prefix(p) => {
                        prefixes.insert(p);
                    }
                    _ => {}
                }
            }
        }
    }
    let unaccounted = found
        .iter()
        .filter(|l| !is_test_label(l))
        .filter(|l| !literals.contains(*l) && !prefixes.iter().any(|p| l.starts_with(p.as_str())))
        .cloned()
        .collect();
    let uncreated = literals
        .into_iter()
        .filter(|l| !found.contains(l) && !absent.contains(l) && !is_test_label(l))
        .collect();
    (unaccounted, uncreated)
}

/// The sources check 2 reads, by crate.
fn scanned_sources(root: &Path) -> BTreeMap<String, Vec<scan::Source>> {
    let dirs = crate_dirs(root);
    scanned_crates()
        .filter_map(|name| Some((name.to_string(), scan::read_crate(dirs.get(name)?))))
        .collect()
}

/// Check 1: the pairs (less `test.*` and exempt labels) the changed tests create that the
/// targets do not, each with the cheapest changed test that creates it.
pub fn check_changed(
    changed_runs: &[TestRun],
    target_pairs: &BTreeSet<Pair>,
    exempt: &BTreeSet<String>,
) -> Vec<(Pair, TestId)> {
    let mut missing: BTreeSet<&Pair> = BTreeSet::new();
    for run in changed_runs {
        for pair in &run.pairs {
            if !is_test_label(&pair.0) && !exempt.contains(&pair.0) && !target_pairs.contains(pair)
            {
                missing.insert(pair);
            }
        }
    }
    missing
        .into_iter()
        .filter_map(|pair| {
            Some((
                pair.clone(),
                cheapest(changed_runs.iter(), pair)?.test.clone(),
            ))
        })
        .collect()
}

/// Condition 7: the problem an unlabelled pipeline in a run makes.
pub fn unlabelled(found: &BTreeMap<Pair, Counts>) -> Option<String> {
    let count = found
        .keys()
        .filter(|(label, _)| label == UNLABELLED)
        .count();
    (count > 0).then(|| {
        format!("{count} unlabelled pipelines; an unlabelled pipeline cannot be tracked, give it a label")
    })
}

/// Condition 5's ratchet: each `profile_absent` label the full run saw under the profile.
pub fn absent_but_seen(absent: &BTreeSet<String>, seen: &BTreeSet<String>) -> Vec<String> {
    absent
        .iter()
        .filter(|label| seen.contains(*label))
        .map(|label| {
            format!(
                "{label} is created under the profile; remove it from profile_absent in {TARGETS}"
            )
        })
        .collect()
}

/// The targets entry for a test, as `--update` writes it.
fn entry(test: &TestId) -> String {
    format!(
        "(package: {:?}, target: {:?}, name: {:?})",
        test.package, test.target, test.name
    )
}

/// HEAD's commit, and whether the tree under the engine holds changes other than the targets
/// file.
fn head_state(root: &Path) -> (String, bool) {
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default()
    };
    let head = git(&["rev-parse", "HEAD"]).trim().to_string();
    let dirty = git(&["status", "--porcelain", "--", "."])
        .lines()
        .any(|line| !line.ends_with(TARGETS));
    (head, dirty)
}

/// The commit a run in parts is of (VER-79). Its programs and results are of no commit if the tree
/// holds changes.
fn clean_head(root: &Path) -> Result<String, String> {
    match head_state(root) {
        (commit, _) if commit.is_empty() => {
            Err("web-storage: git names no commit, and a part is of one".into())
        }
        (_, true) => Err("web-storage: a run in parts needs a tree with no changes".into()),
        (commit, false) => Ok(commit),
    }
}

/// That the tree is still `commit`'s after `what`.
fn still_at(root: &Path, commit: &str, what: &str) -> Result<(), String> {
    match clean_head(root) {
        Ok(now) if now == commit => Ok(()),
        _ => Err(format!(
            "web-storage: the tree changed during {what}, so this is no part of {commit}'s run"
        )),
    }
}

/// Refuses a directory for parts that would change the tree they need unchanged.
fn parts_dir_is_apart(root: &Path, dir: &Path) -> Result<(), String> {
    let git = |args: &[&str]| {
        let output = Command::new("git").args(args).current_dir(root).output();
        output.map_err(|err| format!("web-storage: git: {err}"))
    };
    let whole = root.join(dir);
    // The nearest directory that is there already.
    let real = (whole.ancestors())
        .find_map(|at| at.canonicalize().ok())
        .ok_or("web-storage: --part has no such path")?;
    let top = git(&["rev-parse", "--show-toplevel"])?;
    let top = PathBuf::from(String::from_utf8_lossy(&top.stdout).trim());
    let top = top.canonicalize().unwrap_or(top);
    if !real.starts_with(&top) {
        return Ok(());
    }
    let file = whole.join("part.json");
    let ignored = git(&["check-ignore", "-q", &file.to_string_lossy()])?;
    if ignored.status.success() {
        return Ok(());
    }
    Err(format!(
        "web-storage: {} is in the repository and git does not ignore it, so the first part would \
         change the tree the others need: give a directory outside",
        dir.display()
    ))
}

/// What a job is for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Job {
    /// The targets of one binary in one process, as the pre-merge step runs them.
    Grouped,
    /// One test alone: a target (in `--update`), a changed test, or any test (in `--full`).
    Alone(TestId),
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
    let metadata = metadata(cargo, root)?;
    let problems = source_checks(root, &targets, &scan::packages(&metadata), args.full);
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
    let base = args
        .base
        .clone()
        .unwrap_or_else(|| DEFAULT_BASE.to_string());
    let touched = touched(root, &base)?;
    let in_parts = args.part.is_some() || args.join.is_some();
    // Read before the build: a part is of the commit its programs were built from.
    let commit = if in_parts {
        clean_head(root)?
    } else {
        String::new()
    };
    if let Some(dir) = &args.part {
        parts_dir_is_apart(root, dir)?;
    }
    let started = Instant::now();
    let mut unbuilt = BTreeSet::new();
    let select = if args.full && !in_parts {
        Vec::new()
    } else {
        let wanted = if args.full {
            unbuilt = test_programs(&metadata);
            unbuilt.clone()
        } else {
            let mut wanted = touched.programs();
            wanted.extend(targets.programs());
            wanted
        };
        selection(&metadata, &wanted).unwrap_or_else(|name| {
            println!(
                "web-storage: a test target named {name} needs a feature that is off, \
                 so cargo refuses the name and every test program is built (VER-78)"
            );
            Vec::new()
        })
    };
    let binaries = build(cargo, root, &select)?;
    if in_parts {
        still_at(root, &commit, "the build")?;
        for binary in &binaries {
            unbuilt.remove(&(binary.package.clone(), binary.target.clone()));
        }
        if !unbuilt.is_empty() {
            return Err(format!(
                "web-storage: cargo built no program for {unbuilt:?}"
            ));
        }
    }
    let built = started.elapsed();
    println!(
        "web-storage: {} test binaries of {} crates built or found in {}s",
        binaries.len(),
        CRATES.len(),
        built.as_secs()
    );
    let target_set: BTreeSet<TestId> = targets.tests.iter().cloned().collect();
    let change = change(root, touched, &binaries, &target_set)?;
    println!(
        "web-storage: base {} (merge-base of {base} and HEAD); the change reaches {} tests \
         directly and {} more through helpers ({} reached tests are already targets)",
        &change.diff.base[..change.diff.base.len().min(9)],
        change.direct,
        change.indirect,
        change.already,
    );
    if change.capped.is_none() {
        for test in &change.through {
            println!("web-storage: reached through a helper: {test}");
        }
    }
    for test in &change.unmapped {
        println!(
            "web-storage: note: the reached test {test} is no listed test of a built binary, so \
             it does not run here"
        );
    }
    if let Some((count, helpers)) = &change.capped {
        println!(
            "web-storage: {count} tests are reached only through changed helpers ({}), over \
             {INDIRECT_MAX}; none of them run here and `--full` covers them",
            helpers.iter().cloned().collect::<Vec<_>>().join(", ")
        );
    }
    if let Some(dir) = &args.part {
        return run_parts(root, dir, &binaries, &commit, args);
    }
    let started = Instant::now();
    let native = args.native;

    // The jobs: one process a test in --full, one a binary for the targets otherwise, then the
    // targets one a process (in --update) and the changed tests one a process.
    let mut jobs: Vec<(Binary, Vec<String>, Job)> = Vec::new();
    if args.full {
        for (binary, id) in every_test(&binaries)? {
            jobs.push((binary, vec![id.name.clone()], Job::Alone(id)));
        }
    } else {
        let mut by_binary: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        for test in &targets.tests {
            by_binary
                .entry((test.package.clone(), test.target.clone()))
                .or_default()
                .push(test.name.clone());
        }
        let mut alone: BTreeSet<TestId> = change.run.clone();
        if args.update {
            alone.extend(targets.tests.iter().cloned());
        } else {
            alone.retain(|test| !targets.tests.contains(test));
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
                         test there; run --full --update"
                    ));
                }
            }
            jobs.push((binary.clone(), names, Job::Grouped));
        }
        for test in alone {
            let Some(binary) = binaries
                .iter()
                .find(|b| b.package == test.package && b.target == test.target)
            else {
                continue;
            };
            jobs.push((binary.clone(), vec![test.name.clone()], Job::Alone(test)));
        }
    }
    let test_count: usize = jobs.iter().map(|(_, names, _)| names.len()).sum();
    let mut joined = None;
    let results: Vec<Result<Ran, String>> = if let Some(dir) = &args.join {
        let mut found = Vec::new();
        for package in CRATES {
            found.extend(parts::Part::read(dir, package)?);
        }
        println!(
            "web-storage: {test_count} tests from {} parts in {} ({mode})",
            found.len(),
            dir.display()
        );
        let tests: Vec<TestId> = jobs
            .iter()
            .filter_map(|(_, _, job)| match job {
                Job::Alone(test) => Some(test.clone()),
                Job::Grouped => None,
            })
            .collect();
        let (results, took) = parts::join(found, &tests, &target_set, &commit, args)?;
        joined = Some(took);
        results.into_iter().map(Ok).collect()
    } else {
        println!(
            "web-storage: running {test_count} tests in {} processes ({mode}, {} at a time)",
            jobs.len(),
            self::jobs()
        );
        parallel(jobs.clone(), move |(binary, names, _)| {
            run_and_say(&binary, &names, native)
        })
    };

    // Per-test runs (--full, the changed tests, and the targets in --update) and the pairs the
    // targets made as the pre-merge step runs them.
    let mut runs = Vec::new();
    let mut failures = Vec::new();
    let mut logged = Vec::new();
    let mut grouped_pairs: BTreeSet<Pair> = BTreeSet::new();
    let (mut counted, mut profiled) = (false, false);
    for ((binary, names, job), result) in jobs.iter().zip(results) {
        let ran = result?;
        counted |= ran.counted;
        profiled |= ran.profiled;
        if let Some(tail) = &ran.failed {
            let changed = matches!(job, Job::Alone(test) if change.run.contains(test));
            failures.push(format!(
                "{} {} {}{}:\n{tail}",
                binary.package,
                binary.target,
                names.join(" "),
                if changed && !native {
                    " (a changed test, failed under the WebGPU profile)"
                } else {
                    ""
                }
            ));
        }
        let made = pairs(&ran.logged);
        match job {
            Job::Grouped => grouped_pairs.extend(made.into_keys()),
            Job::Alone(test) => runs.push(TestRun {
                test: test.clone(),
                time: ran.time,
                pairs: made.into_keys().collect(),
            }),
        }
        logged.extend(ran.logged);
    }
    let filed = if args.filed.is_empty() {
        String::new()
    } else {
        format!("; failed once and filed: {}", args.filed.join(", "))
    };
    let elapsed = joined.unwrap_or_else(|| started.elapsed());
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
    let mut problems = Vec::new();

    // Condition 7: an unlabelled pipeline cannot be tracked.
    if let Some(message) = unlabelled(&found) {
        if UNLABELLED_FAILS {
            problems.push(message);
        } else {
            println!("web-storage: warning: {message}");
        }
    }

    // The over-8 comparison, `test.*` pipelines printed only (condition 6).
    let engine_found: BTreeMap<Pair, Counts> = found
        .iter()
        .filter(|((label, _), _)| !is_test_label(label))
        .map(|(pair, counts)| (pair.clone(), *counts))
        .collect();
    let over = over_limit(&engine_found);
    for (label, counts) in over_limit(&found) {
        if is_test_label(&label) {
            println!(
                "web-storage: a test's own pipeline is over 8 ({label}, {}); not checked",
                show(counts)
            );
        }
    }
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

    // Check 2 over the diff (condition 4), against every label this run saw.
    let sources = scanned_sources(root);
    let helpers = listed_helpers(root);
    let seen: BTreeSet<String> = found.keys().map(|(label, _)| label.clone()).collect();
    let absent = targets.absent_labels();
    let scanned = check_labels(root, &sources, &helpers, &change.diff, &seen, &absent);
    for note in &scanned.notes {
        println!("web-storage: note: {note}");
    }
    if !native && !scanned.failures.is_empty() {
        for failure in &scanned.failures {
            println!("web-storage: {failure}");
        }
        problems.push(format!(
            "{} new pipeline labels no test this step ran creates (check 2)",
            scanned.failures.len()
        ));
    }

    let exempt = targets.exempt_labels();
    let (head, dirty) = head_state(root);
    let features = render_features(root);
    if !args.full && !native {
        // Check 1 (condition 2) against the pairs the targets made as the step runs them.
        let changed_runs: Vec<TestRun> = runs
            .iter()
            .filter(|run| change.run.contains(&run.test))
            .cloned()
            .collect();
        let missing = check_changed(&changed_runs, &grouped_pairs, &exempt);
        if args.update {
            // Condition 8: the grouped and per-test runs must agree on what the targets make.
            let per_test: BTreeSet<&Pair> = runs
                .iter()
                .filter(|run| targets.tests.contains(&run.test))
                .flat_map(|run| run.pairs.iter())
                .collect();
            let disagree: Vec<String> = missing
                .iter()
                .filter(|(pair, _)| per_test.contains(pair))
                .map(|((label, sig), _)| format!("{label}#{sig}"))
                .collect();
            if !disagree.is_empty() {
                return Err(format!(
                    "web-storage: the pre-merge run and the per-test run disagree on {}",
                    disagree.join(", ")
                ));
            }
            let updated = update_add_only(&targets, &runs, &change.run);
            for (test, new) in &updated.added {
                println!(
                    "web-storage: --update adds {} for {}",
                    entry(test),
                    new.iter()
                        .map(|(l, s)| format!("{l}#{s}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            let header = Header {
                run: "--update".into(),
                commit: head.clone(),
                dirty,
                log: args.log.clone(),
                tests_run: runs.len(),
                pair_count: engine_found.len(),
            };
            let text = write_targets(&updated.entries, &runs, &targets, &features, &header);
            std::fs::write(root.join(TARGETS), text)
                .map_err(|err| format!("web-storage: {TARGETS}: {err}"))?;
            println!(
                "web-storage: wrote {TARGETS}: {} entries, {} added",
                updated.entries.len(),
                updated.added.len()
            );
        } else if !missing.is_empty() {
            for ((label, sig), test) in &missing {
                println!(
                    "web-storage: {label}#{} ({sig}) from {} is not created by {TARGETS}'s \
                     tests; `web-storage --update` adds {}",
                    &sig[..sig.len().min(6)],
                    test.invocation(),
                    entry(test)
                );
            }
            problems.push(format!(
                "the changed tests create {} pipelines {TARGETS}'s tests do not (check 1); run \
                 `web-storage --update`",
                missing.len()
            ));
        }
    }

    if args.full {
        // Condition 5: the profile_absent list can only be kept true.
        problems.extend(absent_but_seen(&absent, &seen));
        // Condition 4e, informational.
        let (unaccounted, uncreated) = audit_labels(&sources, &helpers, &seen, &absent);
        println!(
            "web-storage: labels the scan cannot account for ({}): {}",
            unaccounted.len(),
            unaccounted.iter().cloned().collect::<Vec<_>>().join(", ")
        );
        println!(
            "web-storage: scanned literal labels no test creates ({}): {}",
            uncreated.len(),
            uncreated.iter().cloned().collect::<Vec<_>>().join(", ")
        );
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
        let cover_time: f64 = new_cover.iter().map(|r| r.time.as_secs_f64()).sum();
        let header = |run: &str| Header {
            run: run.into(),
            commit: head.clone(),
            dirty,
            log: args.log.clone(),
            tests_run: runs.len(),
            pair_count: engine_found.len(),
        };
        if args.update && !native {
            let updated = update_full(&targets, &runs);
            for test in &updated.gone {
                println!("web-storage: dropped {}, no longer a test", entry(test));
            }
            for test in &updated.dropped {
                println!(
                    "web-storage: dropped {}, the other entries make its pipelines",
                    entry(test)
                );
            }
            for (test, new) in &updated.added {
                println!(
                    "web-storage: added {} for {}",
                    entry(test),
                    new.iter()
                        .map(|(l, s)| format!("{l}#{s}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            let kept_time: f64 = runs
                .iter()
                .filter(|r| updated.entries.contains(&r.test))
                .map(|r| r.time.as_secs_f64())
                .sum();
            println!(
                "web-storage: the kept cover is {} tests ({kept_time:.0}s); a fresh cover would \
                 be {} tests ({cover_time:.0}s)",
                updated.entries.len(),
                new_cover.len()
            );
            let text = write_targets(
                &updated.entries,
                &runs,
                &targets,
                &features,
                &header("--full --update"),
            );
            std::fs::write(root.join(TARGETS), text)
                .map_err(|err| format!("web-storage: {TARGETS}: {err}"))?;
            println!("web-storage: wrote {TARGETS}");
        } else {
            let entries: Vec<TestId> = new_cover.iter().map(|r| r.test.clone()).collect();
            let text = write_targets(&entries, &runs, &targets, &features, &header("--full"));
            let dir = crate::target_guard::target_dir(root).join("web-storage");
            let _ = std::fs::create_dir_all(&dir);
            let candidate = dir.join(if native {
                "targets-native.ron"
            } else {
                "targets.ron"
            });
            std::fs::write(&candidate, &text)
                .map_err(|err| format!("{}: {err}", candidate.display()))?;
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
                    "{TARGETS} does not list the render features {}; run --full --update",
                    unlisted
                        .iter()
                        .map(|f| f.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            let missing = uncovered(&runs, &targets);
            if !missing.is_empty() {
                for (label, sig) in &missing {
                    println!("web-storage: {TARGETS} does not create {label} ({sig})");
                }
                problems.push(format!(
                    "{TARGETS} misses {} pipelines the full run creates; run --full --update",
                    missing.len()
                ));
            }
        }
    }
    if !args.full && elapsed > BUDGET {
        println!(
            "web-storage: warning: took {}s, over its {}s budget; trim {TARGETS}",
            elapsed.as_secs(),
            BUDGET.as_secs()
        );
    }
    let base_note = format!(
        ", base {}",
        &change.diff.base[..change.diff.base.len().min(9)]
    );
    if problems.is_empty() {
        Ok(format!(
            "web-storage ok ({mode}{}{}): {} pipelines in {test_count} tests, {} over 8 storage \
             buffers in a stage{}, in {}s{base_note}{filed}",
            match (args.full, &args.join) {
                (true, None) => ", full",
                (true, Some(_)) => ", full, joined",
                (false, _) => "",
            },
            if args.update { ", update" } else { "" },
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
        Err(format!(
            "web-storage: {}{base_note}, tests run in {}s",
            problems.join("; "),
            elapsed.as_secs()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// VER-51 condition 4a: the listed helpers are the ones other files call.
    #[test]
    fn the_listed_helpers_are_the_trees() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        if let Some(problem) = check_listed_helpers(&root) {
            panic!("{problem}");
        }
    }

    fn wanted(list: &[(&str, &str)]) -> BTreeSet<(String, String)> {
        list.iter()
            .map(|(p, t)| (p.to_string(), t.to_string()))
            .collect()
    }

    /// VER-78: the step asks cargo for the programs it runs and no others, and for all of them
    /// when cargo would refuse a name.
    #[test]
    fn the_step_builds_only_the_programs_it_runs() {
        let metadata = serde_json::json!({ "packages": [
            { "name": "a", "features_on": ["default", "world"],
              "targets": [
                { "name": "a", "kind": ["lib"] },
                { "name": "gpu", "kind": ["test"] },
                { "name": "page", "kind": ["test"], "required-features": ["world"] },
                { "name": "both", "kind": ["test"] },
                { "name": "demo", "kind": ["example"] } ] },
            { "name": "b", "features_on": [], "targets": [
                { "name": "gpu", "kind": ["test"] },
                { "name": "both", "kind": ["test"], "required-features": ["extra"] } ] } ] });
        let select = |list: &[(&str, &str)]| selection(&metadata, &wanted(list));
        assert_eq!(
            select(&[("a", "test:gpu"), ("b", "test:gpu"), ("a", "test:page")]).unwrap(),
            ["--test", "gpu", "--test", "page"]
        );
        assert_eq!(
            select(&[("a", "lib"), ("a", "test:gpu")]).unwrap(),
            ["--test", "gpu", "--lib"]
        );
        // A feature that is off in another crate's target of the name.
        assert_eq!(select(&[("a", "test:both")]).unwrap_err(), "both");
        // No such target in the package: the caller reports the test as unmapped.
        assert_eq!(select(&[("b", "test:page")]).unwrap(), ["--lib"]);
    }

    /// VER-78: cargo can be asked for every target by name, so the step on main never falls back
    /// to building every test program.
    #[test]
    fn the_targets_can_be_built_by_name() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let metadata = metadata(&cargo, &root).unwrap();
        let targets =
            Targets::parse(&std::fs::read_to_string(root.join(TARGETS)).unwrap()).unwrap();
        let args = selection(&metadata, &targets.programs()).unwrap_or_else(|name| {
            panic!(
                "{TARGETS} runs a test target named {name}, and a crate has one of that name \
                 behind a feature that is off by default; rename that one"
            )
        });
        for (_, target) in targets.programs() {
            if let Some(name) = target.strip_prefix("test:") {
                assert!(args.iter().any(|arg| arg == name), "{name} is not built");
            }
        }
        // And a run in parts (VER-79), all it runs.
        if let Err(name) = selection(&metadata, &test_programs(&metadata)) {
            panic!(
                "a crate the step covers has a test target named {name}, and another has one of \
                 that name behind a feature that is off by default; rename that one"
            );
        }
    }

    fn run_of(package: &str, name: &str, secs: u64, made: &[(&str, &str)]) -> TestRun {
        TestRun {
            test: TestId {
                package: package.into(),
                target: "lib".into(),
                name: name.into(),
            },
            time: Duration::from_secs(secs),
            pairs: made
                .iter()
                .map(|(l, s)| (l.to_string(), s.to_string()))
                .collect(),
        }
    }

    /// Condition 7: an empty label is read as `<unlabelled>` and reported.
    #[test]
    fn an_unlabelled_pipeline_is_logged_and_reported() {
        let line = format!("{COUNT_LINE}  sig=ab vertex=0 fragment=0 compute=1 test=t");
        let logged = parse_line(&line).unwrap();
        assert_eq!(logged.label, UNLABELLED);
        assert_eq!(logged.counts, [0, 0, 1]);
        assert!(parse_line(&format!("{COUNT_LINE} sig=ab vertex=0")).is_none());
        let found = pairs(&[logged]);
        assert!(unlabelled(&found).unwrap().contains("give it a label"));
        let labelled = pairs(&[parse_line(&line.replace("  sig", " post.a sig")).unwrap()]);
        assert_eq!(unlabelled(&labelled), None);
    }

    /// Condition 5: a `profile_absent` label the profile creates fails `--full`.
    #[test]
    fn the_profile_absent_list_is_kept_true() {
        let absent = BTreeSet::from([
            "renderer.wireframe.static".to_string(),
            "post.seen".to_string(),
        ]);
        let seen = BTreeSet::from(["post.seen".to_string(), "post.other".to_string()]);
        let problems = absent_but_seen(&absent, &seen);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].starts_with("post.seen is created under the profile"));
        let targets = Targets::parse(
            "(profile_absent: [(label: \"renderer.wireframe.static\", reason: \"no polygon mode\")], tests: [])",
        )
        .unwrap();
        assert_eq!(
            targets.absent_labels(),
            BTreeSet::from(["renderer.wireframe.static".to_string()])
        );
    }

    /// Condition 6: `test.*` pairs never enter the cover or the uncovered set.
    #[test]
    fn test_pipelines_are_outside_the_cover() {
        let runs = [
            run_of("p", "fixture_only", 1, &[("test.paint", "a")]),
            run_of("p", "engine", 2, &[("post.tonemap", "b"), ("test.x", "c")]),
        ];
        let (picked, _) = cover(&runs, &BTreeSet::new());
        assert_eq!(names(&picked), ["engine"]);
        let targets = Targets {
            tests: vec![runs[1].test.clone()],
            ..Targets::default()
        };
        assert!(uncovered(&runs, &targets).is_empty());
    }

    /// Check 1 names the pair and the cheapest changed test; `test.*` and exempt labels pass.
    #[test]
    fn check_one_names_the_pair_and_its_cheapest_test() {
        let targets: BTreeSet<Pair> = [("post.a".to_string(), "s".to_string())].into();
        let changed = [
            run_of(
                "euc_post",
                "slow",
                9,
                &[("post.plant", "p1"), ("post.a", "s")],
            ),
            run_of(
                "euc_post",
                "quick",
                2,
                &[("post.plant", "p1"), ("test.plant", "t")],
            ),
            run_of("euc_post", "fixture", 1, &[("fixture.x", "f")]),
        ];
        let exempt = BTreeSet::from(["fixture.x".to_string()]);
        let missing = check_changed(&changed, &targets, &exempt);
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].0, ("post.plant".to_string(), "p1".to_string()));
        assert_eq!(missing[0].1.name, "quick");
    }

    /// Condition 8: `--update` adds the cheapest changed test for each missing pair, and nothing
    /// for `test.*` pairs or pairs an entry already makes.
    #[test]
    fn update_adds_only_what_is_missing() {
        let old = run_of("euc_post", "old", 5, &[("post.a", "s")]);
        let targets = Targets {
            tests: vec![old.test.clone()],
            ..Targets::default()
        };
        let a = run_of("euc_post", "a", 4, &[("post.plant", "p"), ("post.a", "s")]);
        let b = run_of("euc_post", "b", 3, &[("post.plant", "p")]);
        let t = run_of("euc_post", "t", 1, &[("test.plant", "p")]);
        let runs = [old.clone(), a.clone(), b.clone(), t.clone()];
        let changed: BTreeSet<TestId> = [a.test, b.test.clone(), t.test].into();
        let updated = update_add_only(&targets, &runs, &changed);
        assert_eq!(updated.entries, [old.test.clone(), b.test.clone()]);
        assert_eq!(updated.added.len(), 1);
        // A test.* pair alone adds nothing.
        let only_test: BTreeSet<TestId> = [runs[3].test.clone()].into();
        let updated = update_add_only(&targets, &runs, &only_test);
        assert_eq!(updated.entries, [old.test]);
        assert!(updated.added.is_empty());
    }

    /// Condition 9: `--full --update` keeps entries over a cheaper re-pick, drops gone tests and
    /// non-contributors from the last entry back, and is idempotent.
    #[test]
    fn full_update_keeps_entries_and_is_idempotent() {
        let dear = run_of("p", "dear", 20, &[("a", "1"), ("b", "1")]);
        let cheap = run_of("p", "cheap", 1, &[("a", "1"), ("b", "1")]);
        let extra = run_of("p", "extra", 2, &[("b", "1")]);
        let fixture = run_of("p", "fixture", 1, &[("test.x", "1")]);
        let new = run_of("p", "new", 3, &[("c", "1"), ("test.y", "1")]);
        let gone = TestId {
            package: "p".into(),
            target: "lib".into(),
            name: "gone".into(),
        };
        let runs = [
            dear.clone(),
            cheap,
            extra.clone(),
            fixture.clone(),
            new.clone(),
        ];
        let targets = Targets {
            tests: vec![
                dear.test.clone(),
                extra.test.clone(),
                fixture.test.clone(),
                gone.clone(),
            ],
            ..Targets::default()
        };
        let updated = update_full(&targets, &runs);
        // `dear` stays though `cheap` would replace it; `fixture` (test.* only) and `extra` (its
        // pair made by `dear`) go, last first; `gone` is no longer a test; `new` is added.
        assert_eq!(updated.entries, [dear.test.clone(), new.test.clone()]);
        assert_eq!(updated.dropped, [fixture.test.clone(), extra.test.clone()]);
        assert_eq!(updated.gone, [gone]);
        assert_eq!(updated.added.len(), 1);
        let again = Targets {
            tests: updated.entries.clone(),
            ..Targets::default()
        };
        let twice = update_full(&again, &runs);
        assert_eq!(twice.entries, updated.entries);
        assert!(twice.added.is_empty() && twice.dropped.is_empty() && twice.gone.is_empty());
    }

    /// Check 2 on the diff: a literal or `format!` prefix no seen pair carries fails, a
    /// `profile_absent` label passes, a dynamic label is a note, a test line is skipped, and a
    /// changed const reaches the label that names it.
    #[test]
    fn check_two_reads_labels_on_added_lines() {
        let text = "const PASS: &str = \"post.const_plant\";\n\
                    fn register(device: &Device) {\n\
                    let a = GraphicsPipelineDesc::new(\"post.plant\", vs);\n\
                    let b = GraphicsPipelineDesc::new(format!(\"post.ver51_{}\", 1), vs);\n\
                    let c = GraphicsPipelineDesc::new(\"post.seen\", vs);\n\
                    let d = GraphicsPipelineDesc::new(\"renderer.wireframe\", vs);\n\
                    let e = GraphicsPipelineDesc::new(names[i].clone(), vs);\n\
                    let f = GraphicsPipelineDesc::new(PASS, vs);\n\
                    }\n";
        let path = PathBuf::from("/r/crates/rendering/euc_post/src/feature.rs");
        let source = scan::Source {
            path: path.clone(),
            text: text.into(),
            test: vec![false; text.lines().count()],
        };
        let sources = BTreeMap::from([("euc_post".to_string(), vec![source])]);
        let seen = BTreeSet::from(["post.seen".to_string()]);
        let absent = BTreeSet::from(["renderer.wireframe".to_string()]);
        let diff = |lines: &[usize]| changed::Diff {
            base: "m".into(),
            added_lines: BTreeMap::from([(path.clone(), lines.iter().copied().collect())]),
            added_files: BTreeSet::new(),
        };
        let scanned = check_labels(
            Path::new("/r"),
            &sources,
            &[],
            &diff(&[3, 4, 5, 6, 7]),
            &seen,
            &absent,
        );
        assert_eq!(scanned.failures.len(), 2, "{scanned:?}");
        assert!(scanned.failures[0].contains("\"post.plant\""));
        assert!(scanned.failures[1].contains("\"post.ver51_\""));
        assert_eq!(scanned.notes.len(), 1);
        // Only the const's line changed: the label that names it is read.
        let scanned = check_labels(Path::new("/r"), &sources, &[], &diff(&[1]), &seen, &absent);
        assert_eq!(scanned.failures.len(), 1, "{scanned:?}");
        assert!(scanned.failures[0].contains("post.const_plant"));
        // Unchanged lines are not read.
        let scanned = check_labels(Path::new("/r"), &sources, &[], &diff(&[2]), &seen, &absent);
        assert_eq!(scanned, Scanned::default());
    }

    /// Condition 4e: the audit lists labels no site accounts for and literals no test makes.
    #[test]
    fn the_audit_lists_what_the_scan_and_the_run_miss() {
        let text = "fn f() { let a = GraphicsPipelineDesc::new(\"post.made\", vs);\n\
                    let b = GraphicsPipelineDesc::new(\"post.never\", vs);\n\
                    let c = GraphicsPipelineDesc::new(format!(\"post.fx_{}\", 1), vs); }\n";
        let source = scan::Source {
            path: PathBuf::from("/r/a.rs"),
            text: text.into(),
            test: vec![false; 3],
        };
        let sources = BTreeMap::from([("euc_post".to_string(), vec![source])]);
        let found: BTreeSet<String> = ["post.made", "post.fx_2", "post.hidden", "test.x"]
            .map(String::from)
            .into();
        let (unaccounted, uncreated) = audit_labels(&sources, &[], &found, &BTreeSet::new());
        assert_eq!(unaccounted, BTreeSet::from(["post.hidden".to_string()]));
        assert_eq!(uncreated, BTreeSet::from(["post.never".to_string()]));
    }

    #[test]
    fn module_paths_follow_files() {
        let parts = |p: &str| p.split('/').map(String::from).collect::<Vec<_>>();
        assert_eq!(module_prefix(&parts("lib.rs")), "");
        assert_eq!(module_prefix(&parts("a/b.rs")), "a::b::");
        assert_eq!(module_prefix(&parts("a/mod.rs")), "a::");
        assert_eq!(module_prefix(&parts("main.rs")), "");
    }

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
            profile_absent: vec![Exempt {
                label: "geometry.cull.vis".into(),
                reason: "built only above 8 storage buffers".into(),
            }],
            ..Targets::default()
        };
        let features = BTreeSet::from(["euc_x::XFeature".to_string()]);
        let header = Header {
            run: "--full --update".into(),
            commit: "0123456789abcdef".into(),
            dirty: true,
            log: Some("a.log".into()),
            tests_run: 10,
            pair_count: 2,
        };
        let entries: Vec<TestId> = runs.iter().map(|r| r.test.clone()).collect();
        let text = write_targets(&entries, &runs, &kept, &features, &header);
        assert!(text.contains(
            "web-storage --full --update` at 012345678 with uncommitted changes\n// (log a.log): 10 tests run alone"
        ));
        let parsed = Targets::parse(&text).unwrap();
        assert_eq!(parsed.tests, vec![runs[0].test.clone()]);
        assert_eq!(parsed.exempt[0].label, "test.pane");
        assert_eq!(parsed.exempt_crates, kept.exempt_crates);
        assert_eq!(parsed.profile_absent, kept.profile_absent);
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
        let args =
            Args::parse(["--update", "--base", "HEAD~1"].map(String::from).to_vec()).unwrap();
        assert!(args.update && !args.full);
        assert_eq!(args.base.as_deref(), Some("HEAD~1"));
        // `--full --update` names its log.
        assert!(Args::parse(["--full", "--update"].map(String::from).to_vec()).is_err());
        let args = Args::parse(
            ["--full", "--update", "--log", "a.log"]
                .map(String::from)
                .to_vec(),
        )
        .unwrap();
        assert_eq!(args.log.as_deref(), Some("a.log"));
    }

    #[test]
    fn arguments_of_a_run_in_parts() {
        let parse = |line: &str| Args::parse(line.split(' ').map(String::from).collect());
        let args = parse("--full --part d --crates euc_ui,euc_vfx --native").unwrap();
        assert_eq!(args.part, Some(PathBuf::from("d")));
        assert_eq!(args.crates, ["euc_ui", "euc_vfx"]);
        assert!(args.native);
        let args =
            parse("--full --join d --update --log a.log --out x.txt --filed a::b,c").unwrap();
        assert!(args.join == Some(PathBuf::from("d")) && args.update);
        assert_eq!(args.filed, ["a::b", "c"]);
        for refused in [
            "--part d",
            "--join d",
            "--full --part d --join d",
            "--full --part d --update --log a.log",
            "--full --part d --out x.txt",
            "--full --crates euc_ui",
            "--full --part d --filed a",
            "--full --join d --crates euc_ui",
            "--full --part d --crates euc_math",
            "--full --part",
        ] {
            assert!(parse(refused).is_err(), "{refused}");
        }
    }

    /// A run in parts builds the test programs of the crates that a build of the whole workspace has:
    /// one behind a feature too, if another member turns that on.
    #[test]
    fn the_programs_of_a_run_in_parts() {
        let metadata = with_features(serde_json::json!({
            "workspace_members": ["ui 0.1", "math 0.1"],
            "resolve": { "nodes": [
                { "id": "ui 0.1", "features": ["default", "mono-font", "world"] },
                { "id": "math 0.1", "features": [] },
                { "id": "dep 1.0", "features": ["std"] } ] },
            "packages": [
                { "id": "ui 0.1", "name": "euc_ui",
                  "features": { "default": ["world"], "world": [], "mono-font": [], "extra": [] },
                  "targets": [
                    { "name": "euc_ui", "kind": ["lib"] },
                    { "name": "gpu", "kind": ["test"] },
                    { "name": "page", "kind": ["test"], "required-features": ["world"] },
                    { "name": "font", "kind": ["test"], "required-features": ["mono-font"] },
                    { "name": "steam", "kind": ["test"], "required-features": ["extra"] },
                    { "name": "demo", "kind": ["example"] } ] },
                { "id": "dep 1.0", "name": "euc_vfx", "features": {}, "targets": [
                    { "name": "euc_vfx", "kind": ["lib"] } ] },
                { "id": "math 0.1", "name": "euc_math", "features": {}, "targets": [
                    { "name": "euc_math", "kind": ["lib"] },
                    { "name": "det", "kind": ["test"] } ] } ] }));
        let wanted: Vec<(String, String)> = test_programs(&metadata).into_iter().collect();
        let found: Vec<(&str, &str)> = (wanted.iter())
            .map(|(package, target)| (package.as_str(), target.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("euc_ui", "lib"),
                ("euc_ui", "test:font"),
                ("euc_ui", "test:gpu"),
                ("euc_ui", "test:page")
            ]
        );
    }

    /// A part is of a commit with nothing on top, and is not written where it would be on top.
    #[test]
    fn a_part_needs_a_clean_commit() {
        let dir = std::env::temp_dir().join(format!("euc_ws_git_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(clean_head(&dir).unwrap_err().contains("names no commit"));
        let git = |args: &[&str]| {
            let who = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
            let ran = Command::new("git")
                .args(who)
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .current_dir(&dir)
                .output()
                .unwrap();
            assert!(ran.status.success(), "{ran:?}");
        };
        git(&["init", "-q"]);
        std::fs::write(dir.join(".gitignore"), "target/\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "one"]);
        let commit = clean_head(&dir).unwrap();
        still_at(&dir, &commit, "it").unwrap();
        parts_dir_is_apart(&dir, Path::new("target/parts")).unwrap();
        parts_dir_is_apart(&dir, &std::env::temp_dir().join("euc_ws_none")).unwrap();
        assert!(parts_dir_is_apart(&dir, Path::new("parts")).is_err());
        std::fs::write(dir.join("new"), "").unwrap();
        assert!(clean_head(&dir).is_err() && still_at(&dir, &commit, "it").is_err());
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "two"]);
        assert!(clean_head(&dir).is_ok() && still_at(&dir, &commit, "it").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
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
        let packages = scan::packages(&metadata(&cargo, &root).unwrap());
        assert_eq!(
            scan::unknown_renderer_crates(
                &packages,
                CRATES,
                &targets.exempt_crates(),
                scan::read_crate
            ),
            Vec::<String>::new()
        );
        // VER-51 condition 6: no non-test code that can make a pipeline names one `test.*`.
        assert_eq!(check_test_literals(&root, &packages), Vec::<String>::new());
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
