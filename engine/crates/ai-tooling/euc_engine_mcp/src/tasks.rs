//! `tasks_*`: the task board people and agents share.

use std::path::{Path, PathBuf};

use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_agents::{
    task_links, Check, CheckOutcome, LinkSource, LinkState, Task, TaskChange, TaskKind, TaskMeta,
    TaskState, TaskStore,
};
use euc_verify::golden::NoTasksDone;
use euc_verify::FsGoldenStore;
use serde_json::{json, Value};

/// The task board in `<project>/.eucalyptus/tasks/`. Agents can move tasks up to `review`;
/// a person marks them `done` in the studio.
pub struct TaskSurface {
    root: PathBuf,
    store: TaskStore,
    /// What `tasks_get` lists beside the task's assets (`euc_agents::task_links`).
    sources: Vec<Box<dyn LinkSource + Send + Sync>>,
}

impl TaskSurface {
    /// The board under `root`, listing verification's golden proposals as links. The golden
    /// store answers to no board, so the server's copy can never approve a golden.
    pub fn new(root: &Path) -> Self {
        Self::without_link_sources(root).with_link_source(FsGoldenStore::new(root, NoTasksDone))
    }

    /// The board with no link source: `tasks_get` lists the task's assets alone.
    pub fn without_link_sources(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            store: TaskStore::for_project(root),
            sources: Vec::new(),
        }
    }

    /// Adds a source of links, such as a host's own store (AGENT-14).
    pub fn with_link_source(mut self, source: impl LinkSource + Send + Sync + 'static) -> Self {
        self.sources.push(Box::new(source));
        self
    }

    /// The task with its `links`: the items reviewed under it, sorted by kind and id. A link
    /// that cannot be read leaves the task readable, with `links_error` saying why.
    fn get_with_links(&self, id: u64) -> Result<Value, ToolError> {
        let task = self.get(id)?;
        let mut value = task_json(&task);
        let sources: Vec<&dyn LinkSource> = self
            .sources
            .iter()
            .map(|source| source.as_ref() as &dyn LinkSource)
            .collect();
        match task_links(&self.root, &task, &sources) {
            Ok(links) => {
                value["links"] = links
                    .items
                    .iter()
                    .map(|link| {
                        let mut row = json!({
                            "kind": link.kind.as_str(),
                            "id": link.id,
                            "summary": link.summary,
                        });
                        match &link.state {
                            LinkState::Pending => row["state"] = json!("pending"),
                            LinkState::Approved { by } => {
                                row["state"] = json!("approved");
                                row["by"] = json!(by);
                            }
                            LinkState::Rejected { by, reason } => {
                                row["state"] = json!("rejected");
                                row["by"] = json!(by);
                                row["reason"] = json!(reason);
                            }
                        }
                        row
                    })
                    .collect();
            }
            Err(err) => {
                value["links"] = json!([]);
                value["links_error"] = json!(err);
            }
        }
        Ok(value)
    }

    fn get(&self, id: u64) -> Result<Task, ToolError> {
        self.store.get(id).map_err(io)?.ok_or_else(|| {
            ToolError::not_found(format!("task {id}"), "Call tasks_list to see the board.")
        })
    }
}

fn io(err: std::io::Error) -> ToolError {
    ToolError::failed(format!("task board: {err}"))
}

fn task_json(task: &Task) -> Value {
    serde_json::to_value(task).unwrap_or(Value::Null)
}

/// States an agent may set. `done` is left to a person.
const AGENT_STATES: [&str; 4] = ["todo", "in_progress", "review", "cancelled"];

/// Rows `tasks_list` returns when the call does not say.
const PAGE: u64 = 200;

/// The plan fields a task can carry, as JSON schema properties. Names follow `TaskMeta`.
fn meta_schema() -> serde_json::Map<String, Value> {
    let text = |about: &str| json!({ "type": "string", "description": about });
    let list = |about: &str| json!({ "type": "array", "items": { "type": "string" }, "description": about });
    let mut props = serde_json::Map::new();
    props.insert(
        "game".into(),
        text("The game under engine/games/, such as first-game."),
    );
    props.insert(
        "milestone".into(),
        text("The roadmap milestone, such as P1 M2."),
    );
    props.insert(
        "area".into(),
        text("A place in the world: region, district, cell or level."),
    );
    props.insert(
        "chapter".into(),
        text("A place in the story: chapter or mission."),
    );
    props.insert("labels".into(), list("Free labels."));
    props.insert(
        "priority".into(),
        json!({ "enum": ["low", "normal", "high", "urgent"] }),
    );
    props.insert(
        "risk".into(),
        json!({ "enum": ["autonomous", "review_required", "human_required"], "description": "human_required when a named person must approve: protected areas, security, live changes." }),
    );
    props.insert(
        "origin".into(),
        text("Where the task came from: a person, a milestone, a telemetry alert, a finding."),
    );
    props.insert("assignee".into(), text("A person's name or a harness id."));
    props.insert(
        "approvers".into(),
        list("Roles from agents/people.ron, or people's names, who may approve it."),
    );
    props.insert(
        "depends_on".into(),
        json!({ "type": "array", "items": { "type": "integer", "minimum": 1 } }),
    );
    props.insert(
        "spec_refs".into(),
        list("Spec sections, such as docs/game-engine/modules/core/kernel.md#ticks."),
    );
    props.insert(
        "write_set".into(),
        list("Files the work changes, relative to the project root."),
    );
    props.insert(
        "attachments".into(),
        list("Replays, captures, reports or URLs that go with the task."),
    );
    props
}

/// The plan fields named in `args`, for `TaskChange::meta`.
fn meta_fields(args: &Args<'_>) -> Option<serde_json::Map<String, Value>> {
    let fields: serde_json::Map<String, Value> = meta_schema()
        .keys()
        .filter_map(|key| Some((key.clone(), args.get(key)?.clone())))
        .collect();
    (!fields.is_empty()).then_some(fields)
}

fn checks(args: &Args<'_>) -> Result<Vec<Check>, ToolError> {
    let Some(list) = args.get("checks").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    list.iter()
        .enumerate()
        .map(|(index, check)| {
            let field = |key: &str| {
                check
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            };
            let outcome = CheckOutcome::parse(&field("outcome")).ok_or_else(|| {
                ToolError::invalid(
                    format!("/checks/{index}/outcome"),
                    "pass, fail, pending or skipped",
                )
            })?;
            Ok(Check {
                name: field("name"),
                outcome,
                detail: field("detail"),
                link: field("link"),
                ..Check::default()
            })
        })
        .collect()
}

impl AgentSurface for TaskSurface {
    fn namespace(&self) -> &'static str {
        "tasks"
    }

    fn summary(&self) -> &'static str {
        "The project's task board, shared with the people in the studio: list, read, file and update tasks."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let mut filters: Vec<&str> = TaskState::ALL.iter().map(|state| state.as_str()).collect();
        filters.extend(["open", "all"]);
        let kinds: Vec<&str> = TaskKind::ALL.iter().map(|kind| kind.as_str()).collect();
        let id = json!({ "type": "integer", "minimum": 1, "description": "The task number." });
        vec![
            ToolDesc::new(
                "tasks_list",
                "List tasks",
                "Lists tasks on the board with their state, newest first. By default only open tasks (todo, in_progress, review), 200 at a time; pass offset for the next page. Filter by kind, game, milestone, area, chapter, assignee or text.",
                Permission::CatalogueRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"count": {"type": "integer"}, "next_offset": {}, "tasks": {"type": "array"}, "total": {"type": "integer"}}, "required": ["count", "next_offset", "tasks", "total"]}))
            .input(json!({
                "type": "object",
                "properties": {
                    "state": { "enum": filters, "default": "open" },
                    "kind": { "enum": kinds.clone() },
                    "game": { "type": "string" },
                    "milestone": { "type": "string" },
                    "area": { "type": "string" },
                    "chapter": { "type": "string" },
                    "assignee": { "type": "string" },
                    "text": { "type": "string", "description": "Words that must all appear in the title or intent." },
                    "offset": { "type": "integer", "minimum": 0, "default": 0 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 1000, "default": PAGE }
                },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "tasks_get",
                "Read a task",
                "Returns one task: title, intent (what done looks like), kind, state, its history of notes, and its review links (assets and golden proposals) with their state.",
                Permission::CatalogueRead,
            )
            .version(2)
            .example("Task 12", serde_json::json!({"id": 12}))
            .input(json!({
                "type": "object",
                "properties": { "id": id },
                "required": ["id"],
                "additionalProperties": false
            })),
            ToolDesc::new(
                "tasks_create",
                "File a task",
                "Adds a task to the board in the todo state, for work you found but should not do now.",
                Permission::TaskWrite,
            )
            .output(serde_json::json!({"type": "object", "properties": {"created_by": {"type": "string"}, "created_ms": {"type": "integer"}, "id": {"type": "integer"}, "intent": {"type": "string"}, "kind": {"type": "string"}, "notes": {"type": "array"}, "state": {"type": "string"}, "title": {"type": "string"}, "updated_ms": {"type": "integer"}}, "required": ["created_by", "created_ms", "id", "intent", "kind", "notes", "state", "title", "updated_ms"]}))
            .example("File a bug", serde_json::json!({"title": "Crate falls through the dock"}))
            .input({
                let mut props = meta_schema();
                props.insert("title".into(), json!({ "type": "string", "minLength": 1, "maxLength": 200 }));
                props.insert("intent".into(), json!({ "type": "string", "description": "What should be true when it is done." }));
                props.insert("kind".into(), json!({ "enum": kinds.clone(), "default": "feature" }));
                json!({
                    "type": "object",
                    "properties": props,
                    "required": ["title"],
                    "additionalProperties": false
                })
            }),
            ToolDesc::new(
                "tasks_update",
                "Update a task",
                "Moves a task to a new state and/or adds a note. Set in_progress when you start and review when you finish, with a note on what changed and how to check it, write_set listing the files you changed, and checks with the gates and tests you ran. Plan fields given are set; an empty string or list clears one. Only a person can mark a task done.",
                Permission::TaskWrite,
            )
            .example("Move to review with a note", serde_json::json!({"id": 12, "state": "review", "note": "Done; tests pass."}))
            .input({
                let mut props = meta_schema();
                props.insert("id".into(), id.clone());
                props.insert("state".into(), json!({ "enum": AGENT_STATES }));
                props.insert("note".into(), json!({ "type": "string", "maxLength": 4000 }));
                props.insert("title".into(), json!({ "type": "string", "minLength": 1, "maxLength": 200 }));
                props.insert("intent".into(), json!({ "type": "string" }));
                props.insert("kind".into(), json!({ "enum": kinds }));
                props.insert(
                    "checks".into(),
                    json!({
                        "type": "array",
                        "description": "Results that back the work up. A check with an existing name replaces it.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": { "type": "string", "minLength": 1 },
                                "outcome": { "enum": ["pass", "fail", "pending", "skipped"] },
                                "detail": { "type": "string" },
                                "link": { "type": "string", "description": "A report path or URL." }
                            },
                            "required": ["name", "outcome"],
                            "additionalProperties": false
                        }
                    }),
                );
                json!({
                    "type": "object",
                    "properties": props,
                    "required": ["id"],
                    "additionalProperties": false
                })
            }),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        ctx: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let value = match tool {
            "tasks_list" => {
                let filter = args.str("state").unwrap_or("open");
                let same = |key: &str, value: &str| {
                    args.str(key)
                        .is_none_or(|want| want.eq_ignore_ascii_case(value))
                };
                let words: Vec<String> = args
                    .str("text")
                    .unwrap_or("")
                    .to_lowercase()
                    .split_whitespace()
                    .map(str::to_string)
                    .collect();
                let mut tasks = self.store.list().map_err(io)?;
                tasks.retain(|task| {
                    let text = format!("{} {}", task.title, task.intent).to_lowercase();
                    (match filter {
                        "all" => true,
                        "open" => task.state.is_open(),
                        name => task.state.as_str() == name,
                    }) && same("kind", task.kind.as_str())
                        && same("game", &task.meta.game)
                        && same("milestone", &task.meta.milestone)
                        && same("area", &task.meta.area)
                        && same("chapter", &task.meta.chapter)
                        && same("assignee", &task.meta.assignee)
                        && words.iter().all(|word| text.contains(word.as_str()))
                });
                tasks.reverse();
                let total = tasks.len();
                let offset = args.u64("offset").unwrap_or(0) as usize;
                let limit = args.u64("limit").unwrap_or(PAGE) as usize;
                let page: Vec<Value> = tasks
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .map(|task| {
                        let mut row = json!({
                            "id": task.id,
                            "title": task.title,
                            "kind": task.kind.as_str(),
                            "state": task.state.as_str(),
                            "notes": task.notes.len(),
                            "updated_ms": task.updated_ms
                        });
                        for key in ["game", "milestone", "area", "chapter", "assignee"] {
                            if let Some(value) = serde_json::to_value(&task.meta)
                                .ok()
                                .and_then(|meta| meta.get(key).cloned())
                            {
                                row[key] = value;
                            }
                        }
                        row
                    })
                    .collect();
                let next = (offset + page.len() < total).then_some(offset + page.len());
                json!({ "count": page.len(), "total": total, "next_offset": next, "tasks": page })
            }
            "tasks_get" => self.get_with_links(args.required_u64("id")?)?,
            "tasks_create" => {
                let kind = args
                    .str("kind")
                    .and_then(TaskKind::parse)
                    .unwrap_or_default();
                let meta = match meta_fields(&args) {
                    Some(fields) => serde_json::from_value::<TaskMeta>(Value::Object(fields))
                        .map_err(|err| ToolError::invalid("", err.to_string()))?,
                    None => TaskMeta::default(),
                };
                let task = self
                    .store
                    .create_with(
                        args.required_str("title")?,
                        args.str("intent").unwrap_or(""),
                        kind,
                        &ctx.client,
                        meta,
                    )
                    .map_err(io)?;
                task_json(&task)
            }
            "tasks_update" => {
                let id = args.required_u64("id")?;
                self.get(id)?;
                let change = TaskChange {
                    state: args.str("state").and_then(TaskState::parse),
                    note: args.str("note").map(str::to_string),
                    title: args.str("title").map(str::to_string),
                    intent: args.str("intent").map(str::to_string),
                    kind: args.str("kind").and_then(TaskKind::parse),
                    meta: meta_fields(&args),
                    checks: checks(&args)?,
                    ..TaskChange::default()
                };
                let task = self
                    .store
                    .apply(id, &ctx.client, change)
                    .map_err(|err| match err.kind() {
                        std::io::ErrorKind::InvalidInput => ToolError::invalid("", err.to_string()),
                        _ => io(err),
                    })?
                    .ok_or_else(|| ToolError::not_found(format!("task {id}"), "It was removed."))?;
                task_json(&task)
            }
            _ => return Err(ToolError::failed(format!("`{tool}` has no handler"))),
        };
        Ok(value.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_agent_surface::{Grants, Registry};

    #[test]
    fn agents_file_work_and_move_it_to_review_but_not_done() {
        let root = std::env::temp_dir().join(format!("euc_task_surface_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut registry = Registry::new(Grants::all());
        registry.register(TaskSurface::new(&root)).unwrap();
        let ctx = CallContext::new("claude-code");
        let mut call =
            |tool: &str, args: Value| registry.call(tool, &args, &ctx).map(|out| out.value);
        let created = call(
            "tasks_create",
            json!({ "title": "Spin the box", "kind": "feature" }),
        )
        .unwrap();
        assert_eq!(created["id"], 1);
        assert_eq!(created["created_by"], "claude-code");
        let moved = call(
            "tasks_update",
            json!({ "id": 1, "state": "review", "note": "Added a spin system." }),
        )
        .unwrap();
        assert_eq!(moved["state"], "review");
        assert_eq!(moved["notes"][0]["text"], "Added a spin system.");
        let done = call("tasks_update", json!({ "id": 1, "state": "done" })).unwrap_err();
        assert!(matches!(done, ToolError::InvalidInput { ref pointer, .. } if pointer == "/state"));
        let open = call("tasks_list", json!({})).unwrap();
        assert_eq!(open["count"], 1);
        let finished = call("tasks_list", json!({ "state": "done" })).unwrap();
        assert_eq!(finished["count"], 0);
        let planned = call(
            "tasks_create",
            json!({ "title": "Ring art", "milestone": "P1 M2", "area": "ring", "approvers": ["art-lead"] }),
        )
        .unwrap();
        assert_eq!(planned["milestone"], "P1 M2");
        let checked = call(
            "tasks_update",
            json!({ "id": 2, "write_set": ["art/ring.png"], "checks": [{ "name": "goldens", "outcome": "pass" }] }),
        )
        .unwrap();
        assert_eq!(checked["write_set"][0], "art/ring.png");
        assert_eq!(checked["checks"][0]["by"], "claude-code");
        let ring = call("tasks_list", json!({ "milestone": "p1 m2" })).unwrap();
        assert_eq!(
            (ring["count"].clone(), ring["tasks"][0]["area"].clone()),
            (json!(1), json!("ring"))
        );
        let paged = call("tasks_list", json!({ "limit": 1 })).unwrap();
        assert_eq!(
            (paged["total"].clone(), paged["next_offset"].clone()),
            (json!(2), json!(1))
        );
        assert!(call("tasks_update", json!({ "id": 2, "risk": "sometimes" })).is_err());
        assert!(matches!(
            call("tasks_get", json!({ "id": 7 })),
            Err(ToolError::NotFound { .. })
        ));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
