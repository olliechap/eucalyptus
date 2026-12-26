//! The `SurfaceContract` gate (VER-27): every tool's examples run in a fresh session, and each
//! output is checked against the tool's output schema.
//!
//! engine-mcp's contract tests (MCP-09) check that each example passes its tool's *input*
//! schema; this gate *runs* them. [`run_surface_contract`] calls each example on a registry of
//! its own, made by the caller (verification takes `euc_engine_mcp` only as a dev-dependency,
//! so it is handed registries rather than building them). A [`Fixture`] opens what an example
//! names before it runs: an example with `session: "s1"` gets a fresh `session_open` first.
//!
//! Every example ends in one [`Outcome`]. Two of them fail the gate on their own: an output that
//! breaks its schema, and a panic. The others are reported, never passed in silence: an output
//! with no schema to check it against ([`Outcome::Unchecked`]), a refusal that a fresh session
//! explains, such as an entity or asset the example names and the session does not have
//! ([`Outcome::Refused`]), and an example its own tool refuses as a bad call
//! ([`Outcome::BadExample`], a bug in the example or the tool). Refusals and bad calls are held to
//! a checked-in [`ContractBaseline`]: one it does not list fails, and a listed one that now runs
//! fails until it is taken off, so the list only shrinks.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use euc_agent_surface::{
    contract_examples, validate, CallContext, Registry, ToolDesc, ToolError, ToolExample,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::VerifyError;

/// The client name the gate's calls carry in a registry's audit log.
pub const CLIENT: &str = "verify.surface_contract";

/// Something an example needs opened before it runs: when the example's `arg` is a string that
/// starts with `prefix`, the gate first calls `tool` with `args` on the same registry. A fresh
/// registry numbers what it opens from 1, so `session_open` returns the `s1` the examples name.
/// Fixtures run in the order given, for the tools whose names start with `serves` (empty for all).
#[derive(Clone, Debug, PartialEq)]
pub struct Fixture {
    pub serves: &'static str,
    pub arg: &'static str,
    pub prefix: &'static str,
    pub tool: &'static str,
    pub args: Value,
}

/// How one example ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// It ran, and its output passed the tool's output schema.
    Checked,
    /// It ran, and the tool declares no output schema to check it against.
    Unchecked,
    /// The tool refused it for a reason a fresh session explains: something it names is not
    /// there (`not_found`), or the call failed (`failed`, `outcome_unknown`). Judged against the
    /// baseline.
    Refused { code: String, message: String },
    /// A fixture the example needs was refused, so the example did not run. Judged against the
    /// baseline like a refusal.
    FixtureRefused {
        fixture: String,
        code: String,
        message: String,
    },
    /// Fails: the output breaks the tool's output schema.
    BrokeSchema { pointer: String, message: String },
    /// The tool refused the example as a bad call (`invalid_input`, `unknown_tool`,
    /// `permission_denied` and the token codes), so the example does not show a call that works:
    /// a bug in the example or the tool. Judged against the baseline, so a new one fails.
    BadExample { code: String, message: String },
    /// Fails: the call panicked.
    Panicked(String),
}

impl Outcome {
    /// The outcomes that fail the gate whatever the baseline says.
    pub fn fails(&self) -> bool {
        matches!(self, Outcome::BrokeSchema { .. } | Outcome::Panicked(_))
    }

    /// The refusal code a baseline entry matches, for the refusals and bad calls it judges.
    pub fn refusal_code(&self) -> Option<&str> {
        match self {
            Outcome::Refused { code, .. }
            | Outcome::FixtureRefused { code, .. }
            | Outcome::BadExample { code, .. } => Some(code),
            _ => None,
        }
    }
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Outcome::Checked => f.write_str("output matches its schema"),
            Outcome::Unchecked => f.write_str("ran; no output schema to check"),
            Outcome::Refused { code, message } => write!(f, "refused ({code}): {message}"),
            Outcome::FixtureRefused {
                fixture,
                code,
                message,
            } => write!(f, "fixture `{fixture}` refused ({code}): {message}"),
            Outcome::BrokeSchema { pointer, message } => {
                let at = if pointer.is_empty() {
                    String::new()
                } else {
                    format!(" at `{pointer}`")
                };
                write!(f, "output breaks its schema{at}: {message}")
            }
            Outcome::BadExample { code, message } => {
                write!(f, "the tool refuses its own example ({code}): {message}")
            }
            Outcome::Panicked(message) => write!(f, "panicked: {message}"),
        }
    }
}

/// One example's run.
#[derive(Clone, Debug, PartialEq)]
pub struct ExampleRun {
    pub tool: String,
    /// The example's title; the empty call of a tool without examples is `"No arguments"`.
    pub example: String,
    pub outcome: Outcome,
}

/// A refusal the baseline expects: `tool`'s example `example` refused with `code` in a fresh
/// session, and why that is acceptable for now.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedRefusal {
    pub tool: String,
    pub example: String,
    pub code: String,
    /// Why the example cannot run in a fresh session yet. Generated entries say what refused.
    #[serde(default)]
    pub reason: String,
}

/// The refusals the gate accepts, read from `verify/surface_contract.ron`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContractBaseline {
    pub refusals: Vec<ExpectedRefusal>,
}

impl ContractBaseline {
    /// Reads a baseline; a missing file is an empty one.
    pub fn load(path: &Path) -> Result<Self, VerifyError> {
        match std::fs::read_to_string(path) {
            Ok(text) => ron::from_str(&text).map_err(|e| VerifyError::parse(path, e)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(VerifyError::io(path, e)),
        }
    }

    /// The baseline that accepts exactly the refusals in `runs`, keeping the reasons `self`
    /// already gives.
    pub fn from_runs(&self, runs: &[ExampleRun]) -> Self {
        let reasons: BTreeMap<(&str, &str), &str> = self
            .refusals
            .iter()
            .map(|r| ((r.tool.as_str(), r.example.as_str()), r.reason.as_str()))
            .collect();
        let mut refusals: Vec<ExpectedRefusal> = runs
            .iter()
            .filter_map(|run| {
                let code = run.outcome.refusal_code()?;
                let reason = reasons
                    .get(&(run.tool.as_str(), run.example.as_str()))
                    .filter(|reason| !reason.is_empty())
                    .map(|reason| reason.to_string())
                    .unwrap_or_else(|| first_line(&run.outcome.to_string()));
                Some(ExpectedRefusal {
                    tool: run.tool.clone(),
                    example: run.example.clone(),
                    code: code.to_string(),
                    reason,
                })
            })
            .collect();
        refusals.sort();
        Self { refusals }
    }

    /// The baseline as RON, with a header saying what it is.
    pub fn to_ron(&self) -> String {
        let body = ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .expect("a baseline serialises");
        format!(
            "// The SurfaceContract gate's accepted refusals (VER-27): tool examples that cannot run in\n\
             // a fresh session yet, and examples their own tool refuses (`invalid_input`: a bug for the\n\
             // tool's owner). euc_verify's tests/surface_contract.rs fails on a refusal not listed here\n\
             // and on a listed one that now runs. Rewrite with\n\
             // `EUC_BLESS=1 cargo test -p euc_verify --test surface_contract`, and review the diff: an\n\
             // entry added is an example that stopped working.\n{body}\n"
        )
    }
}

fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    if line.chars().count() > 160 {
        let cut: String = line.chars().take(157).collect();
        format!("{cut}...")
    } else {
        line.to_string()
    }
}

/// Every example's run, and the verdict against a baseline.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContractReport {
    pub runs: Vec<ExampleRun>,
}

/// Why the gate fails, one line each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContractFailure {
    /// An outcome that always fails ([`Outcome::fails`]).
    Failed {
        tool: String,
        example: String,
        outcome: String,
    },
    /// A refusal the baseline does not list, or lists with another code.
    NewRefusal {
        tool: String,
        example: String,
        outcome: String,
    },
    /// A baseline entry whose example runs now, or no longer exists.
    StaleBaseline { tool: String, example: String },
}

impl fmt::Display for ContractFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ContractFailure::Failed {
                tool,
                example,
                outcome,
            } => write!(f, "{tool} \"{example}\": {outcome}"),
            ContractFailure::NewRefusal {
                tool,
                example,
                outcome,
            } => write!(
                f,
                "{tool} \"{example}\": {outcome} (not in the baseline: fix the example or the \
                 tool, give it a fixture, or accept it with EUC_BLESS=1)"
            ),
            ContractFailure::StaleBaseline { tool, example } => write!(
                f,
                "{tool} \"{example}\" is in the baseline but no longer refuses; take it off \
                 (EUC_BLESS=1)"
            ),
        }
    }
}

impl ContractReport {
    /// How many examples ended in each kind of outcome.
    pub fn counts(&self) -> BTreeMap<&'static str, usize> {
        let mut counts = BTreeMap::new();
        for run in &self.runs {
            let key = match run.outcome {
                Outcome::Checked => "checked",
                Outcome::Unchecked => "unchecked",
                Outcome::Refused { .. } | Outcome::FixtureRefused { .. } => "refused",
                Outcome::BrokeSchema { .. } => "broke_schema",
                Outcome::BadExample { .. } => "bad_example",
                Outcome::Panicked(_) => "panicked",
            };
            *counts.entry(key).or_insert(0) += 1;
        }
        counts
    }

    /// Everything that fails the gate against `baseline`; empty when it passes.
    pub fn failures(&self, baseline: &ContractBaseline) -> Vec<ContractFailure> {
        let expected: BTreeMap<(&str, &str), &str> = baseline
            .refusals
            .iter()
            .map(|r| ((r.tool.as_str(), r.example.as_str()), r.code.as_str()))
            .collect();
        let mut failures = Vec::new();
        let mut refused = BTreeSet::new();
        for run in &self.runs {
            let key = (run.tool.as_str(), run.example.as_str());
            if run.outcome.fails() {
                failures.push(ContractFailure::Failed {
                    tool: run.tool.clone(),
                    example: run.example.clone(),
                    outcome: run.outcome.to_string(),
                });
            } else if let Some(code) = run.outcome.refusal_code() {
                refused.insert(key);
                if expected.get(&key) != Some(&code) {
                    failures.push(ContractFailure::NewRefusal {
                        tool: run.tool.clone(),
                        example: run.example.clone(),
                        outcome: run.outcome.to_string(),
                    });
                }
            }
        }
        for (tool, example) in expected.keys() {
            if !refused.contains(&(*tool, *example)) {
                failures.push(ContractFailure::StaleBaseline {
                    tool: tool.to_string(),
                    example: example.to_string(),
                });
            }
        }
        failures
    }

    /// One line for the gate's log: the count of each outcome, so a gate that checked no output
    /// schema says so.
    pub fn summary(&self) -> String {
        let counts = self.counts();
        let get = |key| counts.get(key).copied().unwrap_or(0);
        format!(
            "surface-contract: {} examples; {} outputs checked against an output schema, {} ran \
             with no output schema to check, {} refused in a fresh session, {} broke their \
             schema, {} refused as bad calls, {} panicked",
            self.runs.len(),
            get("checked"),
            get("unchecked"),
            get("refused"),
            get("broke_schema"),
            get("bad_example"),
            get("panicked"),
        )
    }
}

/// The codes that mean the call itself was wrong, not that the session lacked something.
fn is_bad_call(error: &ToolError) -> bool {
    matches!(
        error,
        ToolError::UnknownTool { .. }
            | ToolError::InvalidInput { .. }
            | ToolError::PermissionDenied { .. }
            | ToolError::Unauthorized(_)
            | ToolError::QuotaExceeded { .. }
    )
}

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        text.to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "a panic with no message".to_string()
    }
}

/// Runs one example on `registry`: its fixtures, then the call, then the output check.
pub fn run_example(
    registry: &mut Registry,
    tool: &ToolDesc,
    example: &ToolExample,
    fixtures: &[Fixture],
    output_schema: Option<&Value>,
) -> Outcome {
    let ctx = CallContext::new(CLIENT);
    for fixture in fixtures {
        let wanted = tool.name.starts_with(fixture.serves)
            && example
                .args
                .get(fixture.arg)
                .and_then(Value::as_str)
                .is_some_and(|value| value.starts_with(fixture.prefix));
        // A fixture never runs before the tool it stands for (`session_open "s1"` opens s1).
        if !wanted || fixture.tool == tool.name {
            continue;
        }
        match catch_unwind(AssertUnwindSafe(|| {
            registry.call(fixture.tool, &fixture.args, &ctx)
        })) {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => {
                return Outcome::FixtureRefused {
                    fixture: fixture.tool.to_string(),
                    code: error.code().to_string(),
                    message: error.to_string(),
                };
            }
            Err(payload) => {
                return Outcome::Panicked(format!(
                    "fixture `{}`: {}",
                    fixture.tool,
                    panic_message(payload)
                ))
            }
        }
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        registry.call(tool.name, &example.args, &ctx)
    }));
    match result {
        Err(payload) => Outcome::Panicked(panic_message(payload)),
        Ok(Err(error)) if is_bad_call(&error) => Outcome::BadExample {
            code: error.code().to_string(),
            message: error.to_string(),
        },
        Ok(Err(error)) => Outcome::Refused {
            code: error.code().to_string(),
            message: error.to_string(),
        },
        Ok(Ok(output)) => match output_schema {
            None => Outcome::Unchecked,
            Some(schema) => match validate(schema, &output.value) {
                Ok(()) => Outcome::Checked,
                Err(ToolError::InvalidInput { pointer, message }) => {
                    Outcome::BrokeSchema { pointer, message }
                }
                Err(other) => Outcome::BrokeSchema {
                    pointer: String::new(),
                    message: other.to_string(),
                },
            },
        },
    }
}

/// Runs every example of every tool `fresh()` serves, each on a registry `fresh()` makes for it
/// alone, in tool-name order. A tool with no examples whose arguments are all optional runs
/// the empty call, as MCP-09's contract check does. `output_schema` gives a tool's output
/// schema, or `None` when it declares none.
pub fn run_surface_contract(
    mut fresh: impl FnMut() -> Registry,
    fixtures: &[Fixture],
    output_schema: impl Fn(&ToolDesc) -> Option<Value>,
) -> ContractReport {
    let tools: Vec<ToolDesc> = {
        let registry = fresh();
        let mut tools: Vec<ToolDesc> = registry.tools().into_iter().cloned().collect();
        tools.sort_by_key(|tool| tool.name);
        tools
    };
    let mut runs = Vec::new();
    for tool in &tools {
        let schema = output_schema(tool);
        for example in contract_examples(tool) {
            let mut registry = fresh();
            let outcome = run_example(&mut registry, tool, &example, fixtures, schema.as_ref());
            runs.push(ExampleRun {
                tool: tool.name.to_string(),
                example: example.title.to_string(),
                outcome,
            });
        }
    }
    ContractReport { runs }
}

/// The output schemas a catalogue export carries, by tool name: each tool entry's `output`
/// field, when it has one. `catalogue.json` has none yet (engine-mcp's `ToolDesc` has no output
/// schema); the gate reads them from here so it checks them the day the export gains them.
pub fn catalogue_output_schemas(catalogue: &Value) -> BTreeMap<String, Value> {
    let mut schemas = BTreeMap::new();
    for namespace in catalogue["namespaces"].as_array().into_iter().flatten() {
        for tool in namespace["tools"].as_array().into_iter().flatten() {
            if let (Some(name), Some(output)) = (tool["name"].as_str(), tool.get("output"))
                && !output.is_null()
            {
                schemas.insert(name.to_string(), output.clone());
            }
        }
    }
    schemas
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_agent_surface::{AgentSurface, Args, Grants, Permission, ToolOutput};
    use serde_json::json;

    /// A surface with a session opener, a tool that needs a session, and a tool whose output
    /// changes shape on request.
    struct Fake;

    impl AgentSurface for Fake {
        fn namespace(&self) -> &'static str {
            "fake"
        }
        fn summary(&self) -> &'static str {
            "test tools"
        }
        fn tools(&self) -> Vec<ToolDesc> {
            vec![
                ToolDesc::new("fake_open", "Open", "Opens s1.", Permission::SessionManage),
                ToolDesc::new("fake_count", "Count", "A count.", Permission::WorldRead)
                    .input(json!({
                        "type": "object",
                        "properties": {"session": {"type": "string"}, "broken": {"type": "boolean"}},
                        "required": ["session"],
                    }))
                    .example("A count", json!({"session": "s1"}))
                    .example("A broken count", json!({"session": "s1", "broken": true})),
                ToolDesc::new("fake_missing", "Missing", "Not there.", Permission::WorldRead)
                    .example("Something missing", json!({})),
            ]
        }
        fn call(
            &mut self,
            tool: &str,
            args: Args<'_>,
            _ctx: &CallContext,
        ) -> Result<ToolOutput, ToolError> {
            match tool {
                "fake_open" => Ok(ToolOutput::new(json!({"session": "s1"}))),
                "fake_count" => Ok(ToolOutput::new(if args.bool("broken") == Some(true) {
                    json!({"count": "three"})
                } else {
                    json!({"count": 3})
                })),
                _ => Err(ToolError::not_found("the thing", "make it first")),
            }
        }
    }

    fn fresh() -> Registry {
        let mut registry = Registry::new(Grants::all());
        registry.register(Fake).unwrap();
        registry
    }

    fn schemas(tool: &ToolDesc) -> Option<Value> {
        (tool.name == "fake_count").then(|| {
            json!({"type": "object", "properties": {"count": {"type": "integer"}}, "required": ["count"]})
        })
    }

    fn fixtures() -> Vec<Fixture> {
        vec![Fixture {
            serves: "",
            arg: "session",
            prefix: "s",
            tool: "fake_open",
            args: json!({}),
        }]
    }

    #[test]
    fn an_output_that_breaks_its_schema_fails_the_gate() {
        let report = run_surface_contract(fresh, &fixtures(), schemas);
        let outcome = |example: &str| {
            report
                .runs
                .iter()
                .find(|run| run.example == example)
                .map(|run| run.outcome.clone())
                .unwrap()
        };
        assert_eq!(outcome("A count"), Outcome::Checked);
        assert!(
            matches!(outcome("A broken count"), Outcome::BrokeSchema { ref pointer, .. } if pointer == "/count")
        );
        assert_eq!(outcome("No arguments"), Outcome::Unchecked, "fake_open");
        let baseline = ContractBaseline::default().from_runs(&report.runs);
        let failures = report.failures(&baseline);
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert!(failures[0].to_string().contains("A broken count"));
        assert!(report.summary().contains("1 outputs checked"));
    }

    #[test]
    fn refusals_are_held_to_the_baseline_both_ways() {
        let mut report = run_surface_contract(fresh, &fixtures(), |_| None);
        // The registry's own discovery tools run too; keep the fake surface's.
        report.runs.retain(|run| run.tool.starts_with("fake_"));
        // fake_missing refuses: not in an empty baseline, so it fails.
        let failures = report.failures(&ContractBaseline::default());
        assert!(failures.iter().any(
            |f| matches!(f, ContractFailure::NewRefusal { tool, .. } if tool == "fake_missing")
        ));
        // Blessed, it passes; and the baseline round-trips through RON.
        let baseline = ContractBaseline::default().from_runs(&report.runs);
        assert_eq!(baseline.refusals.len(), 1, "{baseline:?}");
        assert_eq!(baseline.refusals[0].code, "not_found");
        let text = baseline.to_ron();
        let read: ContractBaseline = ron::from_str(
            &text
                .lines()
                .filter(|l| !l.starts_with("//"))
                .collect::<String>(),
        )
        .unwrap();
        assert_eq!(read, baseline);
        assert!(report.failures(&baseline).is_empty());
        // An entry whose example now runs is stale.
        let mut stale = baseline.clone();
        stale.refusals.push(ExpectedRefusal {
            tool: "fake_count".into(),
            example: "A count".into(),
            code: "not_found".into(),
            reason: String::new(),
        });
        assert!(matches!(
            report.failures(&stale).as_slice(),
            [ContractFailure::StaleBaseline { tool, .. }] if tool == "fake_count"
        ));
    }

    #[test]
    fn a_missing_fixture_is_a_refusal_and_a_bad_call_always_fails() {
        // No fixture: fake_count still runs (the fake ignores the session), but a refused
        // fixture is reported as one.
        let refusing = vec![Fixture {
            serves: "",
            arg: "session",
            prefix: "s",
            tool: "fake_missing",
            args: json!({}),
        }];
        let report = run_surface_contract(fresh, &refusing, |_| None);
        assert!(report.runs.iter().any(|run| matches!(
            &run.outcome,
            Outcome::FixtureRefused { fixture, code, .. } if fixture == "fake_missing" && code == "not_found"
        )));
        let mut registry = fresh();
        let tool = registry.tool("fake_count").unwrap().clone();
        let bad = ToolExample {
            title: "No session",
            args: json!({}),
        };
        let outcome = run_example(&mut registry, &tool, &bad, &[], None);
        assert!(matches!(outcome, Outcome::BadExample { ref code, .. } if code == "invalid_input"));
        assert!(!outcome.fails(), "judged against the baseline");
        let report = ContractReport {
            runs: vec![ExampleRun {
                tool: "fake_count".into(),
                example: "No session".into(),
                outcome,
            }],
        };
        assert!(matches!(
            report.failures(&ContractBaseline::default()).as_slice(),
            [ContractFailure::NewRefusal { .. }]
        ));
    }

    #[test]
    fn output_schemas_come_from_the_catalogue_when_it_has_them() {
        let catalogue = json!({"namespaces": [{"name": "fake", "tools": [
            {"name": "fake_count", "output": {"type": "object"}},
            {"name": "fake_open"},
        ]}]});
        let schemas = catalogue_output_schemas(&catalogue);
        assert_eq!(schemas.len(), 1);
        assert_eq!(schemas["fake_count"], json!({"type": "object"}));
    }
}
