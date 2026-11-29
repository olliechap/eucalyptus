//! Mutation findings (VER-37): reads the lines `xtask mutants` prints and turns each crate whose
//! tests let too many mutants survive into a `Test` finding an agent can act on: every survivor
//! with its file, line, operator and change, and the command that runs the same mutants again.
//!
//! The lines, as `xtask/src/mutants.rs` prints them:
//!
//! ```text
//! mutation suite: <crate> survival <s> (<n> of <m> survived, <u> unviable, <r> not run) over|within <max>
//! mutation survived: <crate> <file>:<line> <op> <change>
//! mutation rerun: <crate> <command>
//! ```

use crate::finding::{FindingDraft, FindingKind, Location};
use crate::gate::Gate;

/// One mutant the crate's tests did not notice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Survivor {
    /// Relative to the project root.
    pub file: String,
    pub line: u32,
    /// `cmp`, `arith`, `return`...
    pub op: String,
    /// `` `a < b` -> `a >= b` ``.
    pub change: String,
}

/// A crate whose tests let more than the limit of its mutants survive.
#[derive(Clone, Debug, PartialEq)]
pub struct WeakSuite {
    pub krate: String,
    pub survival: f64,
    pub max: f64,
    pub survived: u32,
    pub tested: u32,
    pub survivors: Vec<Survivor>,
    /// The command that runs the same mutants again.
    pub rerun: Vec<String>,
}

fn survivor(rest: &str) -> Option<(String, Survivor)> {
    let mut words = rest.splitn(4, ' ');
    let krate = words.next()?.to_string();
    let place = words.next()?;
    let op = words.next()?.to_string();
    let change = words.next().unwrap_or_default().to_string();
    let (file, line) = place.rsplit_once(':')?;
    Some((
        krate,
        Survivor {
            file: file.to_string(),
            line: line.parse().ok()?,
            op,
            change,
        },
    ))
}

/// `<crate> survival <s> (<n> of <m> survived, ...) over <max>`: the over-limit suites only.
fn weak_suite(rest: &str) -> Option<WeakSuite> {
    let mut words = rest.split_whitespace();
    let krate = words.next()?.to_string();
    if words.next()? != "survival" {
        return None;
    }
    let survival: f64 = words.next()?.parse().ok()?;
    let survived: u32 = words.next()?.trim_start_matches('(').parse().ok()?;
    if words.next()? != "of" {
        return None;
    }
    let tested: u32 = words.next()?.parse().ok()?;
    let rest: Vec<&str> = words.collect();
    let [.., verdict, max] = rest.as_slice() else {
        return None;
    };
    if *verdict != "over" {
        return None;
    }
    Some(WeakSuite {
        krate,
        survival,
        max: max.parse().ok()?,
        survived,
        tested,
        survivors: Vec::new(),
        rerun: Vec::new(),
    })
}

/// The suites over the limit in a mutation run's log, each with its survivors and rerun.
pub fn parse_log(log: &str) -> Vec<WeakSuite> {
    let mut weak: Vec<WeakSuite> = Vec::new();
    let mut survivors: Vec<(String, Survivor)> = Vec::new();
    let mut reruns: Vec<(String, Vec<String>)> = Vec::new();
    for line in log.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("mutation suite: ") {
            weak.extend(weak_suite(rest));
        } else if let Some(rest) = line.strip_prefix("mutation survived: ") {
            survivors.extend(survivor(rest));
        } else if let Some(rest) = line.strip_prefix("mutation rerun: ")
            && let Some((krate, command)) = rest.split_once(' ')
        {
            reruns.push((
                krate.to_string(),
                command.split_whitespace().map(str::to_string).collect(),
            ));
        }
    }
    for suite in &mut weak {
        suite.survivors = survivors
            .iter()
            .filter(|(k, _)| *k == suite.krate)
            .map(|(_, s)| s.clone())
            .collect();
        if let Some((_, command)) = reruns.iter().find(|(k, _)| *k == suite.krate) {
            suite.rerun = command.clone();
        }
    }
    weak
}

/// One `Test` finding per weak suite. Its identity is the crate and its survivors without line
/// numbers, so the same survivors count as the same finding when code above them moves, and new
/// survivors file a new one.
pub fn findings(gate: &Gate, log: &str, evidence: &[String]) -> Vec<FindingDraft> {
    parse_log(log)
        .into_iter()
        .map(|suite| {
            let mut identity = vec!["mutation".to_string(), suite.krate.clone()];
            let mut kept: Vec<String> = suite
                .survivors
                .iter()
                .map(|s| format!("{} {} {}", s.file, s.op, s.change))
                .collect();
            kept.sort();
            identity.extend(kept);
            let mut draft = FindingDraft::new(
                FindingKind::Test,
                format!(
                    "{}: its tests let {} of {} mutants in changed code survive ({:.0}%, limit {:.0}%); add tests that fail on each survivor",
                    suite.krate,
                    suite.survived,
                    suite.tested,
                    suite.survival * 100.0,
                    suite.max * 100.0
                ),
                identity,
            );
            draft.gate = Some(gate.id.clone());
            draft.suspected_crates = vec![suite.krate.clone()];
            draft.locations = suite
                .survivors
                .iter()
                .map(|s| Location {
                    file: s.file.clone(),
                    line: s.line,
                })
                .collect();
            draft.log = suite
                .survivors
                .iter()
                .map(|s| format!("survived: {}:{} {} {}", s.file, s.line, s.op, s.change))
                .collect();
            draft.evidence = evidence.to_vec();
            if !suite.rerun.is_empty() {
                draft.repro = Some(crate::finding::ReproBundle {
                    rerun: suite.rerun.clone(),
                    expected_runtime_s: gate.timeout_s,
                    ..Default::default()
                });
            }
            draft
        })
        .collect()
}

/// What the follow-up task asks for.
pub fn task_intent(finding_id: &str, draft_log: &[String], krate: &str) -> String {
    let mut intent = format!(
        "Mutation testing found weak tests in {krate} ({finding_id}). For each surviving mutant \
         below, add or strengthen a test in {krate} that fails when the code is changed that way, \
         then rerun `cargo run -p xtask -- repro {finding_id}`. Do not weaken the gate or \
         `verify.mutation_survival_max`.\n"
    );
    for line in draft_log {
        intent.push_str("- ");
        intent.push_str(line);
        intent.push('\n');
    }
    intent
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Lines as `xtask mutants` prints them (its `the_report_lines_read_back` and
    /// `a_suite_over_the_limit_is_weak` tests hold the printing side).
    pub(crate) const LOG: &str = "\
mutants: base 306e31f (a day before HEAD's commit), 3 changed files, 14 mutants, 14 selected in 2 crates
mutant 1/8 fixture_weak engine/crates/g/fixture_weak/src/lib.rs:3:12 cmp `sum > max` -> `sum <= max`: survived (0.3 s)
mutation suite: fixture_strong survival 0.00 (0 of 6 survived, 0 unviable, 0 not run) within 0.20
mutation suite: fixture_weak survival 0.75 (6 of 8 survived, 1 unviable, 0 not run) over 0.20
mutation survived: fixture_weak engine/crates/g/fixture_weak/src/lib.rs:3 cmp `sum > max` -> `sum <= max`
mutation survived: fixture_weak engine/crates/g/fixture_weak/src/lib.rs:7 arith `n % 2` -> `n * 2`
mutation survived: fixture_weak engine/crates/g/fixture_weak/src/lib.rs:6 return `fn is_even` body -> `false`
mutation rerun: fixture_weak cargo run --release -p xtask -- mutants --base 306e31f --seed 20786 --max 200 --crate fixture_weak
";

    #[test]
    fn the_weak_suites_are_read_with_their_survivors() {
        let weak = parse_log(LOG);
        assert_eq!(weak.len(), 1, "a suite within the limit is not weak");
        let suite = &weak[0];
        assert_eq!(suite.krate, "fixture_weak");
        assert_eq!((suite.survived, suite.tested), (6, 8));
        assert!((suite.survival - 0.75).abs() < 1e-9 && (suite.max - 0.2).abs() < 1e-9);
        assert_eq!(suite.survivors.len(), 3);
        assert_eq!(
            suite.survivors[1],
            Survivor {
                file: "engine/crates/g/fixture_weak/src/lib.rs".into(),
                line: 7,
                op: "arith".into(),
                change: "`n % 2` -> `n * 2`".into(),
            }
        );
        assert_eq!(suite.rerun[..3], ["cargo", "run", "--release"]);
        assert_eq!(suite.rerun.last().map(String::as_str), Some("fixture_weak"));
        assert!(parse_log("mutation suite: x survival nan (0 of 0 survived) over").is_empty());
        assert!(parse_log("mutation survived: x nowhere").is_empty());
    }
}
