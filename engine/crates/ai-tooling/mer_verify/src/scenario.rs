//! Headless scenarios: a small RON file run through a [`HeadlessSession`].
//!
//! The runner opens nothing itself: the caller hands it a session, either an engine-mcp session
//! through [`McpSession`] (the `session_*` and `ecs_*` tools on a `mer_agent_surface` registry)
//! or any other [`HeadlessSession`]. It makes the scenario's calls at their ticks, steps in
//! chunks of `verify.scenario_step_ticks`, checks each assertion at its tick or at the end,
//! closes the session, and keeps the call log so a failure is reproducible.
//!
//! ```ron
//! Scenario(
//!     id: "sandbox.crate_slides",
//!     duration_ticks: 120,
//!     calls: [
//!         (at_tick: 0, tool: "ecs_spawn", args: {"components": {"Velocity": {"linear": [60, 0, 0]}}}),
//!     ],
//!     assertions: [
//!         EntityCount(with: ["Velocity"], min: 1),
//!         StateHashEquals(at_tick: 60, golden: "goldens/scenarios/crate_slides.60.hash"),
//!     ],
//! )
//! ```
//!
//! Tool arguments are RON maps (`{"key": value}`) and become JSON; the runner adds `session`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use mer_agent_surface::{CallContext, Registry};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::finding::{write_atomic, FindingDraft, FindingKind, ReproBundle};
use crate::VerifyError;

/// One session's tick, live entities and state hash after a step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stepped {
    pub tick: u64,
    pub alive: Option<u64>,
    /// Equal hashes mean equal state (engine-mcp: FNV-1a of the world snapshot, in hex).
    pub hash: String,
}

/// One call the runner made, for the log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CallRecord {
    pub tick: u64,
    pub tool: String,
    pub args: Value,
    pub ok: bool,
    /// The result, or the error text.
    pub result: Value,
}

/// A headless game session the runner drives. engine-mcp sessions implement it through
/// [`McpSession`]; tests use fakes.
pub trait HeadlessSession {
    /// Advances `ticks` ticks.
    fn step(&mut self, ticks: u64) -> Result<Stepped, VerifyError>;
    /// Calls a session tool (`ecs_spawn`, `ecs_set`, ...). The session id is added.
    fn call(&mut self, tool: &str, args: Value) -> Result<Value, VerifyError>;
    /// Live entities that have every component in `with`.
    fn count(&mut self, with: &[String]) -> Result<u64, VerifyError>;
    /// A metric the session reports, such as `server.tick_ms.p99`; `None` when it has none.
    fn metric(&mut self, _key: &str) -> Result<Option<f64>, VerifyError> {
        Ok(None)
    }
    /// How many `event`s were sent so far; `None` when the session does not count them.
    fn event_count(&mut self, _event: &str) -> Result<Option<u64>, VerifyError> {
        Ok(None)
    }
    /// What the session's detectors found, as `(kind, message)`.
    fn detected(&mut self) -> Result<Vec<(FindingKind, String)>, VerifyError> {
        Ok(Vec::new())
    }
    /// Closes the session.
    fn close(&mut self) -> Result<(), VerifyError>;
    /// Every call made so far.
    fn call_log(&self) -> Vec<CallRecord>;
}

/// An engine-mcp session on a tool registry that has the `session_*` and `ecs_*` tools.
pub struct McpSession<'a> {
    registry: &'a mut Registry,
    ctx: CallContext,
    session: String,
    tick: u64,
    log: Vec<CallRecord>,
}

impl<'a> McpSession<'a> {
    /// Opens a session with `session_open`, calling as `client`.
    pub fn open(registry: &'a mut Registry, client: &str) -> Result<Self, VerifyError> {
        let mut session = Self {
            registry,
            ctx: CallContext::new(client),
            session: String::new(),
            tick: 0,
            log: Vec::new(),
        };
        let opened = session.raw("session_open", json!({}))?;
        session.session = opened
            .get("session")
            .and_then(Value::as_str)
            .ok_or_else(|| VerifyError::Session("session_open returned no session id".into()))?
            .to_string();
        Ok(session)
    }

    /// The engine-mcp session id: `s1`.
    pub fn id(&self) -> &str {
        &self.session
    }

    fn raw(&mut self, tool: &str, args: Value) -> Result<Value, VerifyError> {
        let result = self.registry.call(tool, &args, &self.ctx);
        let (ok, value) = match &result {
            Ok(output) => (true, output.value.clone()),
            Err(err) => (false, Value::String(err.to_string())),
        };
        self.log.push(CallRecord {
            tick: self.tick,
            tool: tool.to_string(),
            args,
            ok,
            result: value,
        });
        result
            .map(|output| output.value)
            .map_err(|err| VerifyError::Session(format!("{tool}: {err}")))
    }

    fn with_session(&self, args: Value) -> Value {
        let mut args = match args {
            Value::Object(map) => map,
            Value::Null => serde_json::Map::new(),
            other => {
                let mut map = serde_json::Map::new();
                map.insert("value".into(), other);
                map
            }
        };
        args.insert("session".into(), Value::String(self.session.clone()));
        Value::Object(args)
    }
}

impl HeadlessSession for McpSession<'_> {
    fn step(&mut self, ticks: u64) -> Result<Stepped, VerifyError> {
        let args = self.with_session(json!({ "ticks": ticks }));
        let out = self.raw("session_step", args)?;
        let tick = out
            .get("tick")
            .and_then(Value::as_u64)
            .unwrap_or(self.tick + ticks);
        self.tick = tick;
        Ok(Stepped {
            tick,
            alive: out.get("alive").and_then(Value::as_u64),
            hash: out
                .get("hash")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        })
    }

    fn call(&mut self, tool: &str, args: Value) -> Result<Value, VerifyError> {
        let args = self.with_session(args);
        self.raw(tool, args)
    }

    fn count(&mut self, with: &[String]) -> Result<u64, VerifyError> {
        let args = self.with_session(json!({ "with": with, "limit": 1 }));
        let out = self.raw("ecs_query", args)?;
        out.get("total")
            .and_then(Value::as_u64)
            .ok_or_else(|| VerifyError::Session("ecs_query returned no total".into()))
    }

    fn close(&mut self) -> Result<(), VerifyError> {
        let args = self.with_session(Value::Null);
        self.raw("session_close", args).map(|_| ())
    }

    fn call_log(&self) -> Vec<CallRecord> {
        self.log.clone()
    }
}

/// How the scenario's session runs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionConfig {
    #[serde(default)]
    pub mode: SessionMode,
    #[serde(default)]
    pub deterministic: bool,
    #[serde(default)]
    pub seed: u64,
    #[serde(default)]
    pub net_profile: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum SessionMode {
    #[default]
    Local,
    /// Clients over the loopback conditioner (P3).
    Networked { clients: u32 },
}

/// Who plays: bots arrive with `mer_verify_bots` (P3).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Driver {
    Bot {
        kind: String,
        #[serde(default)]
        script: Option<String>,
        #[serde(default)]
        players: Vec<u32>,
    },
}

/// A tool call at a tick.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioCall {
    pub at_tick: u64,
    pub tool: String,
    #[serde(default)]
    pub args: Value,
}

/// What must hold.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Assertion {
    /// At the end, the session's detectors found none of these kinds.
    NoFindings { kinds: Vec<FindingKind> },
    /// At the end, the session's metric is below `value`.
    MetricBelow { key: String, value: f64 },
    /// At the end, `event` was sent at least `min` times (and at most `max`).
    EventCount {
        event: String,
        min: u64,
        #[serde(default)]
        max: Option<u64>,
    },
    /// At `at_tick`, the state hash equals the one in the file `golden` (relative to the project
    /// root; goldens are a protected path).
    StateHashEquals { at_tick: u64, golden: String },
    /// At `at_tick` (default the end), the live entities with every component in `with` number
    /// at least `min` (and at most `max`).
    EntityCount {
        with: Vec<String>,
        min: u64,
        #[serde(default)]
        max: Option<u64>,
        #[serde(default)]
        at_tick: Option<u64>,
    },
}

impl Assertion {
    /// The tick it is checked at; `None` is the end.
    pub fn at_tick(&self) -> Option<u64> {
        match self {
            Assertion::StateHashEquals { at_tick, .. } => Some(*at_tick),
            Assertion::EntityCount { at_tick, .. } => *at_tick,
            _ => None,
        }
    }

    fn label(&self) -> String {
        match self {
            Assertion::NoFindings { kinds } => format!("NoFindings({kinds:?})"),
            Assertion::MetricBelow { key, value } => format!("MetricBelow({key} < {value})"),
            Assertion::EventCount { event, min, max } => {
                format!(
                    "EventCount({event} >= {min}{})",
                    max.map(|m| format!(", <= {m}")).unwrap_or_default()
                )
            }
            Assertion::StateHashEquals { at_tick, golden } => {
                format!("StateHashEquals(tick {at_tick}, {golden})")
            }
            Assertion::EntityCount { with, min, max, .. } => format!(
                "EntityCount({} >= {min}{})",
                with.join("+"),
                max.map(|m| format!(", <= {m}")).unwrap_or_default()
            ),
        }
    }
}

/// A scenario file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub id: String,
    #[serde(default)]
    pub game: Option<String>,
    #[serde(default)]
    pub map: Option<String>,
    #[serde(default)]
    pub session: SessionConfig,
    #[serde(default)]
    pub drivers: Vec<Driver>,
    #[serde(default)]
    pub calls: Vec<ScenarioCall>,
    pub duration_ticks: u64,
    pub assertions: Vec<Assertion>,
}

impl Scenario {
    /// Reads a scenario. Optional fields may be written bare (`game: "night_shift"`) or as
    /// `Some(..)`.
    pub fn parse(source: &str, text: &str) -> Result<Self, VerifyError> {
        ron::Options::default()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
            .from_str(text)
            .map_err(|err| VerifyError::parse(source, err))
    }

    pub fn load(path: &Path) -> Result<Self, VerifyError> {
        let text = std::fs::read_to_string(path).map_err(|err| VerifyError::io(path, err))?;
        Self::parse(&path.display().to_string(), &text)
    }

    /// What this runner cannot run yet, as a scenario error.
    fn unsupported(&self) -> Option<String> {
        if !self.drivers.is_empty() {
            return Some("bot drivers arrive with mer_verify_bots (P3)".into());
        }
        if let SessionMode::Networked { .. } = self.session.mode {
            return Some("networked sessions arrive with the net soak driver (P3)".into());
        }
        None
    }
}

/// One assertion's result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AssertionResult {
    pub assertion: String,
    pub tick: u64,
    pub passed: bool,
    pub detail: String,
}

/// A scenario run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScenarioReport {
    pub scenario: String,
    pub ticks: u64,
    /// The state hash at every stop, by tick.
    pub hashes: BTreeMap<u64, String>,
    pub assertions: Vec<AssertionResult>,
    pub calls: Vec<CallRecord>,
}

impl ScenarioReport {
    pub fn passed(&self) -> bool {
        self.assertions.iter().all(|a| a.passed)
    }

    /// Writes `report.json` and `calls.jsonl` into `dir`. Returns the call log's path.
    pub fn save(&self, dir: &Path) -> Result<PathBuf, VerifyError> {
        let report = serde_json::to_string_pretty(self).map_err(|err| VerifyError::Scenario {
            id: self.scenario.clone(),
            message: err.to_string(),
        })?;
        write_atomic(&dir.join("report.json"), report.as_bytes())?;
        let mut log = String::new();
        for call in &self.calls {
            log.push_str(&serde_json::to_string(call).unwrap_or_default());
            log.push('\n');
        }
        let path = dir.join("calls.jsonl");
        write_atomic(&path, log.as_bytes())?;
        Ok(path)
    }

    /// A `ScenarioAssertion` finding per failed assertion. `call_log` is where [`Self::save`]
    /// put the log; `rerun` is the command that runs the scenario again.
    pub fn findings(&self, call_log: &str, rerun: &[String]) -> Vec<FindingDraft> {
        self.assertions
            .iter()
            .filter(|a| !a.passed)
            .map(|a| {
                let mut draft = FindingDraft::new(
                    FindingKind::ScenarioAssertion,
                    format!(
                        "{}: {} failed at tick {}: {}",
                        self.scenario, a.assertion, a.tick, a.detail
                    ),
                    vec![self.scenario.clone(), a.assertion.clone()],
                );
                draft.evidence = vec![call_log.to_string()];
                draft.repro = Some(ReproBundle {
                    scenario: Some(self.scenario.clone()),
                    call_log: Some(call_log.to_string()),
                    at_tick: Some(a.tick),
                    rerun: rerun.to_vec(),
                    expected_runtime_s: 60,
                    ..ReproBundle::default()
                });
                draft
            })
            .collect()
    }
}

/// [`run_scenario`] with the project's `verify.scenario_step_ticks`.
pub fn run_scenario_in(
    project_root: &Path,
    scenario: &Scenario,
    session: &mut dyn HeadlessSession,
) -> Result<ScenarioReport, VerifyError> {
    let settings = crate::VerifySettings::load(project_root);
    run_scenario(
        scenario,
        session,
        settings.scenario_step_ticks,
        project_root,
    )
}

/// Runs `scenario` on `session`, stepping at most `step_ticks` at a time
/// (`verify.scenario_step_ticks`). Goldens are read relative to `project_root`. The session is
/// closed at the end, also when an assertion fails; a session error stops the run.
pub fn run_scenario(
    scenario: &Scenario,
    session: &mut dyn HeadlessSession,
    step_ticks: u64,
    project_root: &Path,
) -> Result<ScenarioReport, VerifyError> {
    let failed = |message: String| VerifyError::Scenario {
        id: scenario.id.clone(),
        message,
    };
    if let Some(why) = scenario.unsupported() {
        return Err(failed(why));
    }
    let step_ticks = step_ticks.max(1);
    let mut report = ScenarioReport {
        scenario: scenario.id.clone(),
        ticks: 0,
        hashes: BTreeMap::new(),
        assertions: Vec::new(),
        calls: Vec::new(),
    };
    let result = drive(scenario, session, step_ticks, project_root, &mut report);
    let closed = session.close();
    report.calls = session.call_log();
    result?;
    closed?;
    Ok(report)
}

fn drive(
    scenario: &Scenario,
    session: &mut dyn HeadlessSession,
    step_ticks: u64,
    project_root: &Path,
    report: &mut ScenarioReport,
) -> Result<(), VerifyError> {
    let end = scenario.duration_ticks;
    let mut stops: Vec<u64> = scenario
        .calls
        .iter()
        .map(|c| c.at_tick)
        .chain(scenario.assertions.iter().filter_map(Assertion::at_tick))
        .filter(|t| *t <= end)
        .collect();
    stops.push(end);
    stops.sort_unstable();
    stops.dedup();
    let mut tick = 0;
    let mut hash = None;
    loop {
        // Calls at this tick, then the assertions checked here.
        for call in scenario.calls.iter().filter(|c| c.at_tick == tick) {
            session.call(&call.tool, call.args.clone())?;
        }
        for assertion in &scenario.assertions {
            let here = match assertion.at_tick() {
                Some(at) => at == tick || (at > end && tick == end),
                None => tick == end,
            };
            if here {
                let result = check(assertion, session, tick, hash.as_deref(), project_root)?;
                report.assertions.push(result);
            }
        }
        if tick >= end {
            break;
        }
        let next = stops.iter().copied().find(|t| *t > tick).unwrap_or(end);
        let ticks = (next - tick).min(step_ticks);
        let stepped = session.step(ticks)?;
        tick += ticks;
        if stepped.tick != tick {
            return Err(VerifyError::Scenario {
                id: scenario.id.clone(),
                message: format!(
                    "the session is at tick {} after stepping to {tick}",
                    stepped.tick
                ),
            });
        }
        report.hashes.insert(tick, stepped.hash.clone());
        hash = Some(stepped.hash);
    }
    report.ticks = tick;
    Ok(())
}

fn check(
    assertion: &Assertion,
    session: &mut dyn HeadlessSession,
    tick: u64,
    hash: Option<&str>,
    project_root: &Path,
) -> Result<AssertionResult, VerifyError> {
    let (passed, detail) = match assertion {
        Assertion::NoFindings { kinds } => {
            let found: Vec<String> = session
                .detected()?
                .into_iter()
                .filter(|(kind, _)| kinds.contains(kind))
                .map(|(kind, message)| format!("{kind:?}: {message}"))
                .collect();
            (found.is_empty(), found.join("; "))
        }
        Assertion::MetricBelow { key, value } => match session.metric(key)? {
            Some(actual) => (actual < *value, format!("{key} = {actual}")),
            None => (false, format!("the session does not report {key}")),
        },
        Assertion::EventCount { event, min, max } => match session.event_count(event)? {
            Some(count) => (
                count >= *min && max.is_none_or(|max| count <= max),
                format!("{event} sent {count} times"),
            ),
            None => (false, format!("the session does not count {event}")),
        },
        Assertion::StateHashEquals { golden, .. } => {
            let path = project_root.join(golden);
            let want = std::fs::read_to_string(&path)
                .map(|text| text.trim().to_string())
                .ok();
            match (want, hash) {
                (None, _) => (
                    false,
                    format!("no golden hash at {golden}: propose one for a person to approve"),
                ),
                (Some(_), None) => (false, "no state hash before the first step".into()),
                (Some(want), Some(have)) => (want == have, format!("hash {have}, golden {want}")),
            }
        }
        Assertion::EntityCount { with, min, max, .. } => {
            let count = session.count(with)?;
            (
                count >= *min && max.is_none_or(|max| count <= max),
                format!("{count} entities"),
            )
        }
    };
    Ok(AssertionResult {
        assertion: assertion.label(),
        tick,
        passed,
        detail,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A session whose state is a counter of entities, each tick adding `growth`.
    struct Fake {
        tick: u64,
        entities: u64,
        growth: u64,
        log: Vec<CallRecord>,
        closed: bool,
    }

    impl Fake {
        fn new(growth: u64) -> Self {
            Self {
                tick: 0,
                entities: 0,
                growth,
                log: Vec::new(),
                closed: false,
            }
        }

        fn record(&mut self, tool: &str, args: Value) {
            self.log.push(CallRecord {
                tick: self.tick,
                tool: tool.into(),
                args,
                ok: true,
                result: Value::Null,
            });
        }
    }

    impl HeadlessSession for Fake {
        fn step(&mut self, ticks: u64) -> Result<Stepped, VerifyError> {
            self.record("step", json!(ticks));
            self.tick += ticks;
            self.entities += ticks * self.growth;
            Ok(Stepped {
                tick: self.tick,
                alive: Some(self.entities),
                hash: format!("{:016x}", self.entities),
            })
        }

        fn call(&mut self, tool: &str, args: Value) -> Result<Value, VerifyError> {
            self.record(tool, args);
            if tool == "spawn" {
                self.entities += 1;
            }
            Ok(Value::Null)
        }

        fn count(&mut self, _with: &[String]) -> Result<u64, VerifyError> {
            Ok(self.entities)
        }

        fn metric(&mut self, key: &str) -> Result<Option<f64>, VerifyError> {
            Ok((key == "tick_ms").then_some(2.5))
        }

        fn close(&mut self) -> Result<(), VerifyError> {
            self.closed = true;
            Ok(())
        }

        fn call_log(&self) -> Vec<CallRecord> {
            self.log.clone()
        }
    }

    const SCENARIO: &str = r#"Scenario(
        id: "fake.growth",
        session: (deterministic: true, seed: 7),
        duration_ticks: 150,
        calls: [(at_tick: 0, tool: "spawn"), (at_tick: 100, tool: "spawn", args: {"n": 1})],
        assertions: [
            EntityCount(with: [], min: 1, max: Some(1), at_tick: Some(0)),
            StateHashEquals(at_tick: 90, golden: "goldens/fake.hash"),
            EntityCount(with: [], min: 152),
            MetricBelow(key: "tick_ms", value: 6.0),
            EventCount(event: "Hit", min: 1),
        ],
    )"#;

    #[test]
    fn steps_in_chunks_stops_at_calls_and_assertions_and_checks_each() {
        let root = std::env::temp_dir().join(format!("mer_verify_scenario_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("goldens")).unwrap();
        // After 90 ticks of one a tick, plus the spawn at 0: 91 entities.
        std::fs::write(root.join("goldens/fake.hash"), format!("{:016x}\n", 91)).unwrap();
        let scenario = Scenario::parse("fake.ron", SCENARIO).unwrap();
        assert_eq!(scenario.calls[1].args, json!({"n": 1}));
        let mut fake = Fake::new(1);
        let report = run_scenario(&scenario, &mut fake, 60, &root).unwrap();
        assert!(fake.closed);
        assert_eq!(report.ticks, 150);
        assert_eq!(
            report.hashes.keys().copied().collect::<Vec<_>>(),
            [60, 90, 100, 150]
        );
        let passed: Vec<bool> = report.assertions.iter().map(|a| a.passed).collect();
        assert_eq!(
            passed,
            [true, true, true, true, false],
            "{:#?}",
            report.assertions
        );
        assert!(report.assertions[4].detail.contains("does not count Hit"));
        assert_eq!(report.calls.len(), 2 + 4);

        let log = report.save(&root.join("run")).unwrap();
        let drafts = report.findings(&log.display().to_string(), &["cargo".into()]);
        assert_eq!(drafts.len(), 1);
        assert_eq!(drafts[0].kind, FindingKind::ScenarioAssertion);
        assert_eq!(drafts[0].repro.as_ref().unwrap().at_tick, Some(150));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_spec_example_parses_and_bots_are_refused_until_they_exist() {
        let text = r#"Scenario(
            id: "p3.deck.spawn_and_fire",
            game: "night_shift",
            map: "maps/deck",
            session: (mode: Networked(clients: 4), deterministic: true, seed: 7, net_profile: Some("lan")),
            drivers: [ Bot(kind: "scripted", script: "bots/spawn_fire_reload.ron", players: [0, 1]),
                       Bot(kind: "explorer", players: [2, 3]) ],
            duration_ticks: 3600,
            assertions: [
                NoFindings(kinds: [Crash, Assert, PhysicsExplosion]),
                MetricBelow(key: "server.tick_ms.p99", value: 6.0),
                EventCount(event: "HitVerdict", min: 20),
                StateHashEquals(at_tick: 3600, golden: "goldens/p3/spawn_and_fire.hash"),
            ],
        )"#;
        let scenario = Scenario::parse("spec.ron", text).unwrap();
        let mut fake = Fake::new(0);
        let err = run_scenario(&scenario, &mut fake, 60, Path::new(".")).unwrap_err();
        assert!(err.to_string().contains("P3"), "{err}");
        assert!(Scenario::parse("bad.ron", "Scenario(id: \"x\")").is_err());
    }
}
