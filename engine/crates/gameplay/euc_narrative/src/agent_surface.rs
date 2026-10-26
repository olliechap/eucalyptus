//! `narrative_*`: check a project's missions, play one headless with the mission runner's bot,
//! read its journal, skip it to a checkpoint and, in debug builds, raise events by hand.
//!
//! It lives here behind the `tools` feature (NARR-06); `euc_engine_mcp` registers it. Missions
//! live under `content/` as `.mquest` files. A run lives in the server's memory under an id
//! (`m1`, `m2`, ...) and never touches an open session or the project's saves.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_asset_db::AssetId;
use serde_json::{json, Value};

use crate::quest::{MissionState, NodeState, QuestEffect, QuestEvent, QuestKey, QuestSource};
use crate::runner::{BotStep, MissionRunner, RunEnd};

/// Where missions are looked for, relative to the project root.
pub const NARRATIVE_CONTENT_DIR: &str = "content";
/// The mission source extension.
pub const MISSION_EXTENSION: &str = ".mquest";
const MAX_DEPTH: usize = 16;
/// Runs kept before the oldest is dropped.
const MAX_RUNS: usize = 16;
/// Bot steps a run may take when the call does not say.
const DEFAULT_STEPS: u64 = 1_000;

/// Narrative tools over the project at `root`.
pub struct NarrativeSurface {
    root: PathBuf,
    /// Whether `narrative_set_flag` is offered: debug builds only.
    debug: bool,
    runs: BTreeMap<u32, MissionRunner>,
    next_run: u32,
}

impl NarrativeSurface {
    /// The surface; `narrative_set_flag` is offered only in debug builds.
    pub fn new(root: &Path) -> Self {
        Self::with_debug(root, cfg!(debug_assertions))
    }

    pub fn with_debug(root: &Path, debug: bool) -> Self {
        Self {
            root: root.to_path_buf(),
            debug,
            runs: BTreeMap::new(),
            next_run: 1,
        }
    }

    fn missions(&self) -> Vec<String> {
        fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
            let Ok(entries) = fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if entry.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                if path.is_dir() {
                    if depth < MAX_DEPTH {
                        walk(&path, depth + 1, out);
                    }
                } else if path.to_string_lossy().ends_with(MISSION_EXTENSION) {
                    out.push(path);
                }
            }
        }
        let mut files = Vec::new();
        walk(&self.root.join(NARRATIVE_CONTENT_DIR), 0, &mut files);
        let mut paths: Vec<String> = files
            .iter()
            .filter_map(|p| p.strip_prefix(&self.root).ok())
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .collect();
        paths.sort();
        paths
    }

    /// Reads a project-relative file, refusing paths that leave the root.
    fn read(&self, relative: &str, pointer: &str) -> Result<String, ToolError> {
        let path = Path::new(relative);
        if !path
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
        {
            return Err(ToolError::invalid(
                pointer,
                "use a path relative to the project root, without `..`",
            ));
        }
        let full = self.root.join(path);
        let (Ok(real), Ok(root)) = (full.canonicalize(), self.root.canonicalize()) else {
            return Err(ToolError::not_found(
                format!("`{relative}`"),
                "Call narrative_validate_missions to list the missions.",
            ));
        };
        if !real.starts_with(&root) {
            return Err(ToolError::invalid(
                pointer,
                "the path leaves the project root",
            ));
        }
        fs::read_to_string(&full).map_err(|e| ToolError::failed(format!("{relative}: {e}")))
    }

    fn validate(&self) -> Value {
        let paths = self.missions();
        let findings: Vec<Value> = paths
            .iter()
            .filter_map(|p| {
                let text = match self.read(p, "/") {
                    Ok(text) => text,
                    Err(e) => return Some(json!({ "path": p, "message": e.to_string() })),
                };
                QuestSource::from_ron(&text)
                    .and_then(|src| src.cook(AssetId::from_path(p)))
                    .err()
                    .map(|e| json!({ "path": p, "message": e.to_string() }))
            })
            .collect();
        json!({ "checked": paths.len(), "ok": findings.is_empty(), "findings": findings })
    }

    fn run(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let (text, id) = match (args.str("mission_asset"), args.str("mission")) {
            (Some(path), None) => (self.read(path, "/mission_asset")?, AssetId::from_path(path)),
            (None, Some(text)) => (text.to_string(), AssetId::from_path("inline.mquest")),
            _ => {
                return Err(ToolError::invalid(
                    "/mission_asset",
                    "give mission_asset (a .mquest path) or mission (its RON text), not both",
                ))
            }
        };
        let graph = QuestSource::from_ron(&text)
            .and_then(|src| src.cook(id))
            .map_err(|e| ToolError::invalid("/mission", e.to_string()))?;
        let mut choices = BTreeMap::new();
        if let Some(Value::Object(map)) = args.0.get("choices") {
            for (choice, option) in map {
                let (Ok(choice), Some(option)) = (choice.parse::<u32>(), option.as_u64()) else {
                    return Err(ToolError::invalid(
                        "/choices",
                        "map branch choice ids to option numbers, such as {\"7\": 1}",
                    ));
                };
                choices.insert(choice, option as u32);
            }
        }
        let mut runner =
            MissionRunner::new(Arc::new(graph), args.u64("seed").unwrap_or(0), choices);
        let stop_at = args
            .bool("stop_at_checkpoint")
            .unwrap_or(false)
            .then_some(None);
        let mut log = Vec::new();
        let end = runner
            .run(
                args.u64("max_steps").unwrap_or(DEFAULT_STEPS) as usize,
                stop_at,
                &mut log,
            )
            .map_err(|e| ToolError::failed(e.to_string()))?;
        let run = self.next_run;
        self.next_run += 1;
        let report = report(&format!("m{run}"), &runner, end, &log);
        self.runs.insert(run, runner);
        while self.runs.len() > MAX_RUNS {
            self.runs.pop_first();
        }
        Ok(report)
    }

    fn runner(&mut self, args: &Args<'_>) -> Result<(u32, &mut MissionRunner), ToolError> {
        let name = args.str("run").unwrap_or_default();
        let id = name
            .strip_prefix('m')
            .and_then(|n| n.parse::<u32>().ok())
            .filter(|id| self.runs.contains_key(id))
            .ok_or_else(|| {
                ToolError::not_found(
                    format!("run `{name}`"),
                    "Call narrative_run_mission to start one; the server keeps the last 16.",
                )
            })?;
        Ok((id, self.runs.get_mut(&id).expect("checked above")))
    }

    fn skip(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let (id, runner) = self.runner(&args)?;
        let want = args.u64("checkpoint").map(|c| c as u32);
        let mut log = Vec::new();
        // A checkpoint already reached is restored; otherwise the bot plays on to one.
        let end = match want.filter(|c| runner.journal.checkpoints().any(|r| r == *c)) {
            Some(c) => {
                let mut effects = Vec::new();
                let graph = runner.graph.clone();
                runner
                    .journal
                    .restore(&graph, c, &mut effects)
                    .map_err(|e| ToolError::failed(e.to_string()))?;
                log.push(BotStep {
                    node: None,
                    event: QuestEvent::Start,
                    effects,
                });
                RunEnd::Checkpoint(c)
            }
            None => runner
                .run(
                    args.u64("max_steps").unwrap_or(DEFAULT_STEPS) as usize,
                    Some(want),
                    &mut log,
                )
                .map_err(|e| ToolError::failed(e.to_string()))?,
        };
        Ok(report(&format!("m{id}"), runner, end, &log))
    }

    fn read_journal(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let (id, runner) = self.runner(&args)?;
        Ok(journal_json(&format!("m{id}"), runner))
    }

    fn set_flag(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let kind = args.str("kind").unwrap_or("event");
        let name = args
            .str("name")
            .ok_or_else(|| ToolError::invalid("/name", "name the event, such as `door_open`"))?;
        let key = QuestKey::from_name(name);
        let event = match kind {
            "event" => QuestEvent::Event(key),
            "overlap" => QuestEvent::Overlap(key),
            "interact" => QuestEvent::Interact(key),
            "clock" => QuestEvent::Clock(key),
            "weather" => QuestEvent::Weather(key),
            "dialogue_finished" => QuestEvent::DialogueFinished(key),
            "item" => QuestEvent::Item {
                item: key,
                count: args.u64("count").unwrap_or(1) as u32,
            },
            _ => return Err(ToolError::invalid("/kind", "an unknown event kind")),
        };
        let (id, runner) = self.runner(&args)?;
        let graph = runner.graph.clone();
        let mut effects = Vec::new();
        runner
            .journal
            .apply_event(&graph, event, &mut effects)
            .map_err(|e| ToolError::failed(e.to_string()))?;
        Ok(json!({
            "run": format!("m{id}"),
            "event": format!("{event:?}"),
            "effects": effects.iter().map(effect_json).collect::<Vec<_>>(),
            "journal": journal_json(&format!("m{id}"), runner),
        }))
    }
}

fn effect_json(e: &QuestEffect) -> Value {
    Value::String(format!("{e:?}"))
}

fn state_name(s: MissionState) -> &'static str {
    match s {
        MissionState::Inactive => "inactive",
        MissionState::Active => "active",
        MissionState::Succeeded => "succeeded",
        MissionState::Failed => "failed",
    }
}

fn journal_json(run: &str, r: &MissionRunner) -> Value {
    let j = &r.journal;
    let nodes_in = |want: NodeState| -> Vec<u32> {
        r.graph
            .nodes()
            .filter(|(id, _)| j.node(&r.graph, *id) == Some(want))
            .map(|(id, _)| id)
            .collect()
    };
    json!({
        "run": run,
        "state": state_name(j.state),
        "objectives": j.objectives.iter().map(|o| json!({
            "id": o.id,
            "state": format!("{:?}", o.state).to_lowercase(),
            "count": o.count,
            "need": o.need,
            "optional": o.optional,
        })).collect::<Vec<_>>(),
        "choices": j.choices.iter().map(|(c, o)| json!({ "choice": c, "option": o })).collect::<Vec<_>>(),
        "checkpoint": j.checkpoint,
        "checkpoints": j.checkpoints().collect::<Vec<_>>(),
        "armed": nodes_in(NodeState::Armed),
        "latched": nodes_in(NodeState::Latched),
        "journal_hash": r.journal_hash(),
    })
}

fn report(run: &str, r: &MissionRunner, end: RunEnd, log: &[BotStep]) -> Value {
    let end = match end {
        RunEnd::Succeeded => json!("succeeded"),
        RunEnd::Failed => json!("failed"),
        RunEnd::Stalled => json!("stalled"),
        RunEnd::OutOfSteps => json!("out_of_steps"),
        RunEnd::Checkpoint(c) => json!({ "checkpoint": c }),
    };
    json!({
        "run": run,
        "end": end,
        "steps": log.iter().map(|s| json!({
            "node": s.node,
            "event": format!("{:?}", s.event),
            "effects": s.effects.iter().map(effect_json).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "journal": journal_json(run, r),
    })
}

const RUN_PROPERTY: &str = "Which run, as narrative_run_mission returned it: `m1`, `m2`, ...";

impl AgentSurface for NarrativeSurface {
    fn namespace(&self) -> &'static str {
        "narrative"
    }

    fn summary(&self) -> &'static str {
        "Check the project's missions, play one headless with a bot, read its journal and skip it to a checkpoint."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let run_only = json!({
            "type": "object",
            "properties": { "run": { "type": "string", "minLength": 1, "description": RUN_PROPERTY } },
            "required": ["run"],
            "additionalProperties": false
        });
        let mut tools = vec![
            ToolDesc::new(
                "narrative_validate_missions",
                "Validate missions",
                "Cooks every mission (.mquest) under content/ and returns a finding for each that fails: a parse error, a cycle with the node on it, an unreachable node, a gate or branch that cannot work.",
                Permission::AssetRead,
            ),
            ToolDesc::new(
                "narrative_run_mission",
                "Run a mission",
                "Plays a mission headless with a bot that does whatever the journal waits for next: it enters the trigger volume, uses the prompt, holds enough of the item, raises the event, and answers each branch from `choices` (option 0 otherwise). Returns each step with its effects, how the run ended and the journal, and keeps the run for the other narrative tools. The same mission, seed and choices give the same journal hash.",
                Permission::SessionManage,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "mission_asset": { "type": "string", "minLength": 1, "description": "A .mquest file relative to the project root." },
                    "mission": { "type": "string", "minLength": 1, "description": "A mission's RON text, instead of a file." },
                    "choices": { "type": "object", "description": "Branch choice id to option number, such as {\"7\": 1}." },
                    "seed": { "type": "integer", "minimum": 0 },
                    "max_steps": { "type": "integer", "minimum": 1, "maximum": 100000, "description": "Default 1000." },
                    "stop_at_checkpoint": { "type": "boolean", "description": "Stop at the first checkpoint reached." }
                },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "narrative_read_journal",
                "Read a run's journal",
                "The journal of a run: mission state, objectives with counts, branch answers, the checkpoints it can go back to, armed and latched nodes, and the journal hash.",
                Permission::WorldRead,
            )
            .example("A run's journal", serde_json::json!({"run": "m1"}))
            .input(run_only),
            ToolDesc::new(
                "narrative_skip_to_checkpoint",
                "Skip to a checkpoint",
                "Moves a run to a checkpoint. One it already reached is restored: the journal rewinds there and what follows it plays again. Otherwise the bot plays on until that checkpoint, or the next one when none is given.",
                Permission::WorldWrite,
            )
            .example("Skip ahead", serde_json::json!({"run": "m1"}))
            .input(json!({
                "type": "object",
                "properties": {
                    "run": { "type": "string", "minLength": 1, "description": RUN_PROPERTY },
                    "checkpoint": { "type": "integer", "minimum": 0 },
                    "max_steps": { "type": "integer", "minimum": 1, "maximum": 100000 }
                },
                "required": ["run"],
                "additionalProperties": false
            })),
        ];
        if self.debug {
            tools.push(
                ToolDesc::new(
                    "narrative_set_flag",
                    "Raise a quest event (debug)",
                    "Debug builds only. Raises one event in a run's journal by hand, as if gameplay had: a named gameplay event (the default), a trigger volume entered, a prompt used, a clock window, a weather state, a finished conversation, or an item count. Returns the effects and the journal.",
                    Permission::WorldWrite,
                )
                .example("Set a story flag", serde_json::json!({"run": "m1", "name": "met_captain"}))
                .input(json!({
                    "type": "object",
                    "properties": {
                        "run": { "type": "string", "minLength": 1, "description": RUN_PROPERTY },
                        "kind": { "enum": ["event", "overlap", "interact", "clock", "weather", "dialogue_finished", "item"] },
                        "name": { "type": "string", "minLength": 1 },
                        "count": { "type": "integer", "minimum": 0, "description": "For `item`: how many the player now holds." }
                    },
                    "required": ["run", "name"],
                    "additionalProperties": false
                })),
            );
        }
        tools
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        _: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        match tool {
            "narrative_validate_missions" => Ok(ToolOutput::new(self.validate())),
            "narrative_run_mission" => self.run(args).map(ToolOutput::new),
            "narrative_read_journal" => self.read_journal(args).map(ToolOutput::new),
            "narrative_skip_to_checkpoint" => self.skip(args).map(ToolOutput::new),
            "narrative_set_flag" if self.debug => self.set_flag(args).map(ToolOutput::new),
            _ => Err(ToolError::failed(format!("`{tool}` has no handler"))),
        }
    }
}
