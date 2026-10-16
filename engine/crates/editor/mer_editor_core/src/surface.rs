//! The `editor` agent surface: every command, the history, undo, the selection and staged
//! review as tools, so a harness drives the editor the way a person does (invariant 7).
//!
//! Tool names follow the registry's `<namespace>_<verb>` rule, so the spec's `editor.invoke` is
//! `editor_invoke` and `editor.cmd.<id>` is `editor_cmd_<id with dots as underscores>`. Every
//! tool needs `editor.drive`. Changes are made as the calling agent, and staged for review
//! while `editor.agent.require_review` is on. There is no tool to accept staged work: only a
//! person does that.
//!
//! The surface wraps an [`EditorSession`] behind a mutex. The studio does not serve it to
//! `mer_engine_mcp` yet, since the MCP server runs in its own process; the contract tests
//! below run it through a [`mer_agent_surface::Registry`].

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

use mer_agent_surface::{
    AgentSurface, Args, CallContext, Grants, Permission, ToolDesc, ToolError, ToolOutput,
};
use serde_json::{json, Value as Json};

use crate::core::EditorCore;
use crate::error::EditorError;
use crate::ids::{Author, DocumentId, TxGroupId};
use crate::transaction::{HistoryFilter, TxOp, TxStore};

/// The seven invariants every agent working on the editor keeps.
pub const INVARIANTS: [&str; 7] = [
    "Panels never change world, assets or settings directly; every edit goes through an EditorCommand and a Transaction.",
    "Every undoable command has an exact inverse; undo-all then redo-all restores the same values.",
    "No toolkit (egui) types in any public API or outside ui adapter modules.",
    "The main thread never blocks on IO, cooking, search, network or agent calls; use jobs and show progress.",
    "Agent changes are staged and visible until a person (or an approved policy) accepts them.",
    "Every user-facing string is a LocKey; every interactive widget has an accessibility name.",
    "Every GUI action is reachable through the agent surface with the same result.",
];

/// An editor and the store its commands change.
pub struct EditorSession<S> {
    pub core: EditorCore,
    pub store: S,
    /// The document undo and new changes apply to when a call names none.
    pub focus: DocumentId,
}

impl<S: TxStore> EditorSession<S> {
    pub fn new(core: EditorCore, store: S, focus: DocumentId) -> Self {
        Self { core, store, focus }
    }
}

/// The tool name for a command id: `settings.set` is `editor_cmd_settings_set`.
pub fn command_tool(id: &str) -> String {
    let verb: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    format!("editor_cmd_{verb}")
}

/// Tool names must be `&'static str`. Each distinct name is leaked once per process.
fn static_name(name: String) -> &'static str {
    static NAMES: OnceLock<Mutex<BTreeMap<String, &'static str>>> = OnceLock::new();
    let names = NAMES.get_or_init(|| Mutex::new(BTreeMap::new()));
    let mut names = names.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(found) = names.get(&name) {
        return found;
    }
    let leaked: &'static str = Box::leak(name.clone().into_boxed_str());
    names.insert(name, leaked);
    leaked
}

/// The `editor` namespace over a shared session.
pub struct EditorSurface<S> {
    session: Arc<Mutex<EditorSession<S>>>,
    /// What commands may do, checked again by the dispatcher.
    grants: Grants,
    /// Command tools by name, to their command ids.
    commands: BTreeMap<&'static str, &'static str>,
    tools: Vec<ToolDesc>,
}

fn object(properties: Json, required: &[&str]) -> Json {
    json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false})
}

impl<S: TxStore + Send + 'static> EditorSurface<S> {
    pub fn new(session: Arc<Mutex<EditorSession<S>>>, grants: Grants) -> Self {
        let drive = Permission::EditorDrive;
        let mut tools = vec![
            ToolDesc::new("editor_list_commands", "List editor commands", "Every command the editor runs, with its arguments schema, permission, undo behaviour and shortcuts. Filter by words in the label or id.", drive)
                .input(object(json!({"filter": {"type": "string"}}), &[])),
            ToolDesc::new("editor_invoke", "Run an editor command", "Runs a command by id with JSON arguments, as you. Its changes form one transaction, staged for review while the project requires it. `run` groups your changes so a person can undo the whole run.", drive)
                .input(object(json!({"id": {"type": "string"}, "args": {"type": "object"}, "stage": {"type": "boolean"}, "run": {"type": "string"}, "document": {"type": "string"}}), &["id"])),
            ToolDesc::new("editor_history", "Read the edit history", "Transactions newest first, with author, time and what changed. Filter by document, author name and time.", drive)
                .input(object(json!({"document": {"type": "string"}, "author": {"type": "string"}, "since_ms": {"type": "integer", "minimum": 0}, "limit": {"type": "integer", "minimum": 1}}), &[])),
            ToolDesc::new("editor_undo", "Undo your last change", "Takes back your own last change in a document, or with `group` every change of one of your runs. Never another participant's change.", drive)
                .input(object(json!({"document": {"type": "string"}, "group": {"type": "integer", "minimum": 1}}), &[])),
            ToolDesc::new("editor_redo", "Redo your last undone change", "Applies your last undone change in a document again.", drive)
                .input(object(json!({"document": {"type": "string"}}), &[])),
            ToolDesc::new("editor_selection_get", "Read the selection", "The selected items and the primary one.", drive),
            ToolDesc::new("editor_selection_set", "Change the selection", "Replaces the selection. Items are tagged objects such as {\"kind\": \"setting\", \"key\": \"editor.max_fps\"}. Not an undo step.", drive)
                .input(object(json!({"items": {"type": "array", "items": {"type": "object"}}}), &["items"])),
            ToolDesc::new("editor_stage_list", "List staged changes", "Groups of changes waiting for a person to accept or reject them.", drive),
            ToolDesc::new("editor_stage_review", "Review a staged group", "Every change in a staged group, as forward and inverse patches per target.", drive)
                .input(object(json!({"group_id": {"type": "integer", "minimum": 1}}), &["group_id"])),
            ToolDesc::new("editor_invariants", "Read the editor's invariants", "The rules every change to the editor keeps.", drive),
        ];
        let mut commands = BTreeMap::new();
        if let Ok(session) = session.lock() {
            for info in session.core.dispatcher.list() {
                let name = static_name(command_tool(info.id));
                if commands.insert(name, info.id).is_some() {
                    continue;
                }
                let summary = static_name(format!(
                    "{} Runs the `{}` command; see editor_invoke.",
                    info.help, info.id
                ));
                let title = static_name(info.label.clone());
                tools.push(
                    ToolDesc::new(name, title, summary, drive).input(info.args_schema.clone()),
                );
            }
        }
        Self {
            session,
            grants,
            commands,
            tools,
        }
    }
}

fn tool_error(error: EditorError) -> ToolError {
    match error {
        EditorError::UnknownCommand(id) => ToolError::not_found(
            format!("command `{id}`"),
            "Call editor_list_commands to see the commands.",
        ),
        EditorError::Args { reason, .. } => ToolError::invalid("", reason),
        EditorError::Permission { id, permission } => ToolError::PermissionDenied {
            tool: id,
            permission,
        },
        other => ToolError::failed(other.to_string()),
    }
}

fn author(ctx: &CallContext, run: Option<&str>) -> Author {
    if ctx.client == "studio" {
        Author::local("")
    } else {
        Author::agent(&ctx.client, run.map(str::to_string))
    }
}

impl<S: TxStore + Send + 'static> AgentSurface for EditorSurface<S> {
    fn namespace(&self) -> &'static str {
        "editor"
    }

    fn summary(&self) -> &'static str {
        "Drive the editor: run its commands, read and undo history, select, and review staged changes."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        self.tools.clone()
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        ctx: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        let mut guard = self
            .session
            .lock()
            .map_err(|_| ToolError::failed("the editor session is unavailable"))?;
        let session = &mut *guard;
        let document = args
            .str("document")
            .map(DocumentId::new)
            .unwrap_or_else(|| session.focus.clone());
        let run = |session: &mut EditorSession<S>,
                   id: &str,
                   json: &Json,
                   who: &Author,
                   stage: bool,
                   document: DocumentId|
         -> Result<Json, ToolError> {
            let invoked = session
                .core
                .invoke_by_id(
                    id,
                    json,
                    who,
                    &self.grants,
                    &mut session.store,
                    document,
                    stage,
                )
                .map_err(tool_error)?;
            let tx_ids: Vec<u64> = match invoked.undone {
                Some(outcome) => vec![outcome.id().0],
                None => invoked.tx.iter().map(|tx| tx.0).collect(),
            };
            Ok(json!({
                "tx_id": invoked.tx.map(|tx| tx.0),
                "tx_ids": tx_ids,
                "staged": invoked.staged,
                "label": invoked.label,
                "result": invoked.result,
            }))
        };
        let value = match tool {
            "editor_list_commands" => {
                let all = session.core.export_commands();
                match args.str("filter").filter(|f| !f.trim().is_empty()) {
                    Some(filter) => {
                        let hits: Vec<&str> = session
                            .core
                            .dispatcher
                            .search(filter, usize::MAX)
                            .into_iter()
                            .map(|hit| hit.id)
                            .collect();
                        Json::Array(
                            all.as_array()
                                .into_iter()
                                .flatten()
                                .filter(|c| c["id"].as_str().is_some_and(|id| hits.contains(&id)))
                                .cloned()
                                .collect(),
                        )
                    }
                    None => all,
                }
            }
            "editor_invoke" => {
                let id = args.required_str("id")?;
                let who = author(ctx, args.str("run"));
                let json = args.get("args").cloned().unwrap_or_else(|| json!({}));
                let stage = args.bool("stage").unwrap_or(false);
                run(session, id, &json, &who, stage, document)?
            }
            "editor_history" => {
                let filter = HistoryFilter {
                    document: args.str("document").map(DocumentId::new),
                    author: None,
                    since_ms: args.u64("since_ms"),
                    limit: None,
                };
                let name = args.str("author");
                let limit = args.u64("limit").unwrap_or(100) as usize;
                let list: Vec<_> = session
                    .core
                    .transactions
                    .history(&filter)
                    .into_iter()
                    .filter(|tx| name.is_none_or(|name| tx.author.name == name))
                    .take(limit)
                    .collect();
                serde_json::to_value(list).map_err(|e| ToolError::failed(e.to_string()))?
            }
            "editor_undo" => {
                let who = author(ctx, None);
                match args.u64("group") {
                    Some(group) => run(
                        session,
                        "edit.undo_group",
                        &json!({"group": group}),
                        &who,
                        false,
                        document,
                    )?,
                    None => run(session, "edit.undo", &json!({}), &who, false, document)?,
                }
            }
            "editor_redo" => {
                let who = author(ctx, None);
                run(session, "edit.redo", &json!({}), &who, false, document)?
            }
            "editor_selection_get" => {
                let selection = session.core.selection();
                json!({"items": selection.items(), "primary": selection.primary(), "generation": selection.generation()})
            }
            "editor_selection_set" => {
                let who = author(ctx, None);
                let items = args.get("items").cloned().unwrap_or_else(|| json!([]));
                run(
                    session,
                    "selection.set",
                    &json!({"items": items}),
                    &who,
                    false,
                    document,
                )?
            }
            "editor_stage_list" => Json::Array(
                session
                    .core
                    .transactions
                    .staged_groups()
                    .into_iter()
                    .map(|group| {
                        let labels: Vec<&str> = group
                            .transactions
                            .iter()
                            .map(|tx| tx.label.as_str())
                            .collect();
                        json!({
                            "group_id": group.group.0,
                            "author": group.author,
                            "tx_count": group.transactions.len(),
                            "summary": labels.join("; "),
                        })
                    })
                    .collect(),
            ),
            "editor_stage_review" => {
                let group = TxGroupId(args.required_u64("group_id")?);
                let staged = session.core.transactions.staged_ops(group);
                if staged.is_empty() {
                    return Err(ToolError::not_found(
                        format!("staged {group}"),
                        "Call editor_stage_list to see what waits for review.",
                    ));
                }
                Json::Array(
                    staged
                        .into_iter()
                        .map(|(tx, ops)| {
                            json!({
                                "tx": tx,
                                "ops": ops.iter().map(op_json).collect::<Vec<_>>(),
                            })
                        })
                        .collect(),
                )
            }
            "editor_invariants" => json!(INVARIANTS),
            name => match self.commands.get(name) {
                Some(id) => {
                    let who = author(ctx, None);
                    run(session, id, args.0, &who, false, document)?
                }
                None => {
                    return Err(ToolError::UnknownTool {
                        name: name.into(),
                        hint: "Call editor_list_commands.".into(),
                    })
                }
            },
        };
        Ok(ToolOutput::new(value))
    }
}

fn op_json(op: &TxOp) -> Json {
    match op {
        TxOp::Patch {
            target,
            forward,
            inverse,
        } => {
            json!({"op": "patch", "target": target, "forward": forward.to_json(), "inverse": inverse.to_json()})
        }
        other => json!({"op": other.describe()}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::MemoryStore;
    use crate::transaction::TxTarget;
    use mer_agent_surface::Registry;
    use mer_reflect::Value;

    fn registry(grants: Grants) -> (Registry, Arc<Mutex<EditorSession<MemoryStore>>>) {
        let store =
            MemoryStore::new().with(TxTarget::setting("editor.max_fps", None), Value::I64(144));
        let session = Arc::new(Mutex::new(EditorSession::new(
            EditorCore::new(),
            store,
            DocumentId::new("settings"),
        )));
        let mut registry = Registry::new(grants.clone());
        registry
            .register(EditorSurface::new(Arc::clone(&session), grants))
            .unwrap();
        (registry, session)
    }

    fn fps(session: &Arc<Mutex<EditorSession<MemoryStore>>>) -> Value {
        let session = session.lock().unwrap();
        session
            .store
            .read(&TxTarget::setting("editor.max_fps", None))
            .unwrap()
    }

    #[test]
    fn every_command_is_a_tool_and_listed() {
        let (registry, session) = registry(Grants::all());
        let session = session.lock().unwrap();
        for info in session.core.dispatcher.list() {
            let name = command_tool(info.id);
            let tool = registry
                .tool(&name)
                .unwrap_or_else(|| panic!("no tool {name}"));
            assert_eq!(tool.permission, Permission::EditorDrive);
        }
        drop(session);
        let mut registry = registry;
        let listed = registry
            .call(
                "editor_list_commands",
                &json!({}),
                &CallContext::new("claude-code"),
            )
            .unwrap();
        let ids: Vec<&str> = listed
            .value
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["id"].as_str())
            .collect();
        assert!(ids.contains(&"edit.undo") && ids.contains(&"inspector.set"));
        let undo = listed
            .value
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "edit.undo")
            .unwrap();
        assert_eq!(undo["keybindings"], json!(["Ctrl+Z"]));
        assert_eq!(undo["permission"], "editor.drive");
    }

    #[test]
    fn agent_edits_are_staged_attributed_and_only_a_person_accepts_them() {
        let (mut registry, session) = registry(Grants::all());
        let agent = CallContext::new("claude-code");
        let set = json!({
            "id": "inspector.set",
            "args": {"targets": [{"kind": "setting", "key": "editor.max_fps"}], "path": "/", "value": 60},
            "run": "perf-1"
        });
        let out = registry.call("editor_invoke", &set, &agent).unwrap();
        assert_eq!(out.value["staged"], true);
        assert_eq!(fps(&session), Value::I64(60), "staged changes show");
        let staged = registry
            .call("editor_stage_list", &json!({}), &agent)
            .unwrap();
        let group = staged.value[0]["group_id"].as_u64().unwrap();
        assert_eq!(staged.value[0]["author"]["name"], "claude-code");
        let review = registry
            .call("editor_stage_review", &json!({"group_id": group}), &agent)
            .unwrap();
        assert_eq!(review.value[0]["ops"][0]["target"]["key"], "editor.max_fps");
        // The agent cannot accept its own work.
        let accept = registry.call("editor_cmd_stage_accept", &json!({"group": group}), &agent);
        assert!(
            matches!(accept, Err(ToolError::Failed(ref m)) if m.contains("Only a person")),
            "{accept:?}"
        );
        // It can undo its own run as a group.
        registry
            .call("editor_undo", &json!({"group": group}), &agent)
            .unwrap();
        assert_eq!(fps(&session), Value::I64(144));
        let history = registry
            .call("editor_history", &json!({"author": "claude-code"}), &agent)
            .unwrap();
        assert_eq!(history.value[0]["state"], "undone");
    }

    #[test]
    fn a_person_through_the_surface_gets_plain_undo_and_selection() {
        let (mut registry, session) = registry(Grants::all());
        let studio = CallContext::new("studio");
        registry
            .call(
                "editor_cmd_inspector_set",
                &json!({"targets": [{"kind": "setting", "key": "editor.max_fps"}], "path": "/", "value": 90}),
                &studio,
            )
            .unwrap();
        assert_eq!(fps(&session), Value::I64(90));
        let undo = registry.call("editor_undo", &json!({}), &studio).unwrap();
        assert_eq!(undo.value["tx_ids"].as_array().unwrap().len(), 1);
        assert_eq!(fps(&session), Value::I64(144));
        registry.call("editor_redo", &json!({}), &studio).unwrap();
        assert_eq!(fps(&session), Value::I64(90));
        let nothing = registry.call("editor_redo", &json!({}), &studio);
        assert!(matches!(nothing, Err(ToolError::Failed(ref m)) if m.contains("Nothing to redo")));

        registry
            .call(
                "editor_selection_set",
                &json!({"items": [{"kind": "setting", "key": "editor.max_fps"}]}),
                &studio,
            )
            .unwrap();
        let got = registry
            .call("editor_selection_get", &json!({}), &studio)
            .unwrap();
        assert_eq!(got.value["primary"]["key"], "editor.max_fps");
        let bad = registry.call("editor_invoke", &json!({"id": "edit.fly"}), &studio);
        assert!(matches!(bad, Err(ToolError::NotFound { .. })));
        let invalid = registry.call(
            "editor_invoke",
            &json!({"id": "inspector.set", "args": {"path": "/"}}),
            &studio,
        );
        assert!(
            matches!(invalid, Err(ToolError::InvalidInput { .. })),
            "{invalid:?}"
        );
        let invariants = registry
            .call("editor_invariants", &json!({}), &studio)
            .unwrap();
        assert_eq!(invariants.value.as_array().unwrap().len(), 7);
    }

    #[test]
    fn a_read_only_server_cannot_drive_the_editor() {
        let (mut registry, _) = registry(Grants::read_only());
        let denied = registry.call(
            "editor_list_commands",
            &json!({}),
            &CallContext::new("codex"),
        );
        assert!(matches!(denied, Err(ToolError::PermissionDenied { .. })));
    }
}
