//! `engine_*`: what the engine is, what it has built, and what is still to do, and lexical
//! search over its specs, design decisions and public symbols (MCP-12).

use std::path::{Path, PathBuf};

use euc_agent_surface::{
    agent_tool, AgentSurface, Args, CallContext, ToolDesc, ToolError, ToolOutput,
};
use euc_agents::{TaskState, TaskStore};
use euc_knowledge::{load_modules, Hit, ModuleSpec, SearchIndex, MODULES_DIR};
use euc_reflect::Reflect;
use serde_json::{json, Value};

/// Engine status and the module catalogue, read from the specs in `docs/game-engine/modules/`.
pub struct EngineSurface {
    root: PathBuf,
    /// The search index, read at the first search and again when a search asks to `refresh`.
    index: Option<(PathBuf, SearchIndex)>,
}

/// Results a search returns when it names no `limit`, and the most it returns.
const SEARCH_LIMIT: u32 = 10;
const SEARCH_LIMIT_MAX: u32 = 50;
/// Characters of a spec section's text a result shows.
const SNIPPET_CHARS: usize = 400;

impl EngineSurface {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            index: None,
        }
    }

    /// The index over this root's specs and crates, or, for a game's own repository with no
    /// module specs, over the engine checkout this server was built from (MCP-20).
    fn index(&mut self, refresh: bool) -> Result<(&Path, &SearchIndex), ToolError> {
        if refresh || self.index.is_none() {
            let source = if self.root.join(MODULES_DIR).is_dir() {
                self.root.clone()
            } else {
                euc_knowledge::engine_checkout().to_path_buf()
            };
            if !source.join(MODULES_DIR).is_dir() {
                return Err(ToolError::not_found(
                    format!("module specs in {MODULES_DIR}"),
                    format!(
                        "Search reads an engine checkout's specs and crates; the server's project root is {}.",
                        self.root.display()
                    ),
                ));
            }
            let index = SearchIndex::load(&source).map_err(|e| ToolError::failed(e.to_string()))?;
            self.index = Some((source, index));
        }
        let (source, index) = self.index.as_ref().expect("the index was just read");
        Ok((source.as_path(), index))
    }

    fn modules(&self) -> Result<Vec<ModuleSpec>, ToolError> {
        load_modules(&self.root).map_err(|err| {
            ToolError::not_found(
                format!("module specs in {MODULES_DIR}"),
                format!(
                    "The server's project root is {}. ({err})",
                    self.root.display()
                ),
            )
        })
    }

    fn status(&self) -> Value {
        let modules = load_modules(&self.root).unwrap_or_default();
        let started = modules.iter().filter(|spec| spec.started()).count();
        let tasks = TaskStore::for_project(&self.root)
            .list()
            .unwrap_or_default();
        let count = |state: TaskState| tasks.iter().filter(|task| task.state == state).count();
        json!({
            "engine": "Eucalyptus",
            "version": env!("CARGO_PKG_VERSION"),
            "project": self.root.display().to_string(),
            "modules": {
                "total": modules.len(),
                "started": started,
                "not_started": modules.len() - started
            },
            "games": self.games(),
            "tasks": {
                "todo": count(TaskState::Todo),
                "in_progress": count(TaskState::InProgress),
                "review": count(TaskState::Review)
            },
            "next": "engine_modules shows what each module has built; asset_list finds assets; tasks_list shows the board."
        })
    }

    /// Game plugin crates under `engine/games/`.
    fn games(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(self.root.join("engine/games")) else {
            return Vec::new();
        };
        let mut games: Vec<String> = entries
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.path().join("Cargo.toml").is_file())
            .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
            .collect();
        games.sort();
        games
    }
}

#[derive(Reflect)]
struct StatusArgs {}

#[derive(Reflect)]
struct ModulesArgs {
    /// Only this group, such as `core` or `rendering`.
    group: Option<String>,
    /// Only modules that have (true) or have not (false) been started.
    started: Option<bool>,
}

#[derive(Reflect)]
struct SpecSearchArgs {
    /// Words to find, such as `resource subscriptions`. A section must hold every word.
    query: String,
    /// Only files whose path holds this, such as `modules/core` or `build/`.
    path: Option<String>,
    /// Results to skip. Default 0.
    offset: Option<u32>,
    /// At most this many results, 1 to 50. Default 10.
    limit: Option<u32>,
    /// Read the specs and crates again first, after they changed. Default false.
    refresh: Option<bool>,
}

#[derive(Reflect)]
struct DecisionSearchArgs {
    /// A decision id such as `EMCP-D7`, or words a decision, rationale or rejected alternative holds.
    query: String,
    /// Results to skip. Default 0.
    offset: Option<u32>,
    /// At most this many results, 1 to 50. Default 10.
    limit: Option<u32>,
    /// Read the specs and crates again first, after they changed. Default false.
    refresh: Option<bool>,
}

#[derive(Reflect)]
struct SymbolSearchArgs {
    /// A name or words of one, such as `SearchIndex` or `tile layer`.
    query: String,
    /// Only this kind: fn, struct, enum, trait, type, const, static or mod.
    kind: Option<String>,
    /// Only this crate, such as `euc_ecs`.
    crate_name: Option<String>,
    /// Results to skip. Default 0.
    offset: Option<u32>,
    /// At most this many results, 1 to 50. Default 10.
    limit: Option<u32>,
    /// Read the specs and crates again first, after they changed. Default false.
    refresh: Option<bool>,
}

/// One page of hits: `total`, `offset` and the results `show` makes.
fn page<T>(
    hits: &[Hit<'_, T>],
    offset: Option<u32>,
    limit: Option<u32>,
    show: impl Fn(&Hit<'_, T>) -> Value,
) -> Value {
    let offset = offset.unwrap_or(0) as usize;
    let limit = limit.unwrap_or(SEARCH_LIMIT).clamp(1, SEARCH_LIMIT_MAX) as usize;
    let results: Vec<Value> = hits.iter().skip(offset).take(limit).map(show).collect();
    let next = (offset + results.len() < hits.len()).then_some(offset + results.len());
    json!({ "total": hits.len(), "offset": offset, "next_offset": next, "results": results })
}

fn snippet(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() > SNIPPET_CHARS {
        let cut: String = text.chars().take(SNIPPET_CHARS - 3).collect();
        format!("{cut}...")
    } else {
        text
    }
}

fn need_words(query: &str) -> Result<(), ToolError> {
    if query.chars().any(|c| c.is_alphanumeric()) {
        Ok(())
    } else {
        Err(ToolError::invalid(
            "/query",
            "give at least one word to find",
        ))
    }
}

#[derive(Reflect)]
struct ModuleArgs {
    /// The module name from engine_modules, such as `ecs` or `engine-mcp`.
    name: String,
}

impl EngineSurface {
    /// Summarises the engine and this project: version, how many modules are started, the games, and the open tasks. Call it first.
    #[agent_tool(name = "engine_status", title = "Engine status", permission = CatalogueRead, version = 1)]
    fn engine_status(&self, _: StatusArgs) -> Result<Value, ToolError> {
        Ok(self.status())
    }

    /// Lists the engine modules from their specs: group, layer, crates, whether work has started, and the first thing still to do.
    #[agent_tool(name = "engine_modules", title = "List engine modules", permission = CatalogueRead, version = 1)]
    fn engine_modules(&self, args: ModulesArgs) -> Result<Value, ToolError> {
        let modules: Vec<Value> = self
            .modules()?
            .iter()
            .filter(|spec| args.group.as_ref().is_none_or(|group| &spec.group == group))
            .filter(|spec| args.started.is_none_or(|started| spec.started() == started))
            .map(|spec| {
                json!({
                    "name": spec.name,
                    "title": spec.title,
                    "group": spec.group,
                    "layer": spec.layer,
                    "crates": spec.crates,
                    "started": spec.started(),
                    "next": first_sentence(&spec.todo)
                })
            })
            .collect();
        Ok(json!({ "count": modules.len(), "modules": modules }))
    }

    /// Returns one module's spec summary: crates, phase, the full done and still-to-do status, its sections, and the spec path to read for detail.
    #[agent_tool(name = "engine_module", title = "Read a module", permission = CatalogueRead, version = 1, example = r#"{"name": "ecs"}"#)]
    fn engine_module(&self, args: ModuleArgs) -> Result<Value, ToolError> {
        let name = args.name;
        let modules = self.modules()?;
        let Some(spec) = modules.iter().find(|spec| spec.name == name) else {
            let names: Vec<&str> = modules.iter().map(|spec| spec.name.as_str()).collect();
            return Err(ToolError::not_found(
                format!("module `{name}`"),
                format!("Modules: {}.", names.join(", ")),
            ));
        };
        Ok(json!({
            "name": spec.name,
            "title": spec.title,
            "group": spec.group,
            "layer": spec.layer,
            "crates": spec.crates,
            "phase": spec.phase,
            "started": spec.started(),
            "done": spec.done,
            "todo": spec.todo,
            "sections": spec.sections,
            "path": spec.path.to_string_lossy().replace('\\', "/")
        }))
    }
}

impl EngineSurface {
    /// Finds spec sections (module and build specs) that hold every word of the query, best first: file, title, heading with its anchor, line and the start of the text. Lexical, no model.
    #[agent_tool(name = "engine_spec_search", title = "Search the specs", permission = CatalogueRead, version = 1, example = r#"{"query": "resource subscriptions", "path": "modules/"}"#)]
    fn engine_spec_search(&mut self, args: SpecSearchArgs) -> Result<Value, ToolError> {
        need_words(&args.query)?;
        let (_, index) = self.index(args.refresh.unwrap_or(false))?;
        let hits = index.search_specs(&args.query, args.path.as_deref());
        Ok(page(&hits, args.offset, args.limit, |hit| {
            let s = hit.item;
            json!({
                "path": s.path,
                "title": s.title,
                "heading": s.heading,
                "anchor": s.anchor,
                "line": s.line,
                "score": hit.score,
                "text": snippet(&s.text)
            })
        }))
    }

    /// Finds rows of the module specs' design-decision tables by id (`EMCP-D7`) or by words in the decision, rationale or rejected alternatives, best first, with the spec and line.
    #[agent_tool(name = "engine_decision_search", title = "Search design decisions", permission = CatalogueRead, version = 1, example = r#"{"query": "EMCP-D7"}"#)]
    fn engine_decision_search(&mut self, args: DecisionSearchArgs) -> Result<Value, ToolError> {
        need_words(&args.query)?;
        let (_, index) = self.index(args.refresh.unwrap_or(false))?;
        let hits = index.search_decisions(&args.query);
        Ok(page(&hits, args.offset, args.limit, |hit| {
            let d = hit.item;
            json!({
                "id": d.id,
                "decision": d.decision,
                "rationale": d.rationale,
                "alternatives": d.alternatives,
                "path": d.path,
                "line": d.line,
                "score": hit.score
            })
        }))
    }

    /// Finds public items (fn, struct, enum, trait, type, const, static, mod) of the engine's crates by name, best first, an exact name first: crate, kind, file, line and the declaring line.
    #[agent_tool(name = "engine_symbol_search", title = "Search public symbols", permission = CatalogueRead, version = 1, example = r#"{"query": "TileMapAsset", "kind": "struct"}"#)]
    fn engine_symbol_search(&mut self, args: SymbolSearchArgs) -> Result<Value, ToolError> {
        need_words(&args.query)?;
        const KINDS: [&str; 8] = [
            "fn", "struct", "enum", "trait", "type", "const", "static", "mod",
        ];
        if let Some(kind) = args.kind.as_deref()
            && !KINDS.contains(&kind)
        {
            return Err(ToolError::invalid(
                "/kind",
                format!("one of {}", KINDS.join(", ")),
            ));
        }
        let (_, index) = self.index(args.refresh.unwrap_or(false))?;
        let hits = index.search_symbols(
            &args.query,
            args.kind.as_deref(),
            args.crate_name.as_deref(),
        );
        Ok(page(&hits, args.offset, args.limit, |hit| {
            let s = hit.item;
            json!({
                "name": s.name,
                "kind": s.kind,
                "crate": s.crate_name,
                "path": s.path,
                "line": s.line,
                "signature": s.signature,
                "score": hit.score
            })
        }))
    }
}

impl AgentSurface for EngineSurface {
    fn namespace(&self) -> &'static str {
        "engine"
    }

    fn summary(&self) -> &'static str {
        "Engine status and the module catalogue: what each module has built and what is still to do, and lexical search over the specs, design decisions and public symbols."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        vec![
            Self::engine_status_tool().output(serde_json::json!({"type": "object", "properties": {"engine": {"type": "string"}, "games": {"type": "array"}, "modules": {"type": "object", "properties": {"not_started": {"type": "integer"}, "started": {"type": "integer"}, "total": {"type": "integer"}}}, "next": {"type": "string"}, "project": {"type": "string"}, "tasks": {"type": "object", "properties": {"in_progress": {"type": "integer"}, "review": {"type": "integer"}, "todo": {"type": "integer"}}}, "version": {"type": "string"}}, "required": ["engine", "games", "modules", "next", "project", "tasks", "version"]})),
            Self::engine_modules_tool(),
            Self::engine_module_tool(),
            Self::engine_spec_search_tool().output(search_output()),
            Self::engine_decision_search_tool().output(search_output()),
            Self::engine_symbol_search_tool().output(search_output()),
        ]
    }

    fn call(
        &mut self,
        tool: &str,
        args: Args<'_>,
        ctx: &CallContext,
    ) -> Result<ToolOutput, ToolError> {
        match tool {
            "engine_status" => self.engine_status_call(args, ctx),
            "engine_modules" => self.engine_modules_call(args, ctx),
            "engine_module" => self.engine_module_call(args, ctx),
            "engine_spec_search" => self.engine_spec_search_call(args, ctx),
            "engine_decision_search" => self.engine_decision_search_call(args, ctx),
            "engine_symbol_search" => self.engine_symbol_search_call(args, ctx),
            _ => Err(ToolError::failed(format!("`{tool}` has no handler"))),
        }
    }
}

/// What every search returns: a page of results.
fn search_output() -> Value {
    json!({"type": "object", "properties": {"total": {"type": "integer"}, "offset": {"type": "integer"}, "next_offset": {"type": ["integer", "null"]}, "results": {"type": "array", "items": {"type": "object"}}}, "required": ["total", "offset", "next_offset", "results"]})
}

/// Up to the first full stop, capped at 160 characters.
fn first_sentence(text: &str) -> String {
    let end = text.find(". ").map(|at| at + 1).unwrap_or(text.len());
    let sentence = &text[..end];
    if sentence.chars().count() > 160 {
        let cut: String = sentence.chars().take(157).collect();
        format!("{cut}...")
    } else {
        sentence.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surface() -> EngineSurface {
        EngineSurface::new(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.."))
    }

    fn call(tool: &str, args: Value) -> Result<Value, ToolError> {
        surface()
            .call(tool, Args(&args), &CallContext::new("test"))
            .map(|out| out.value)
    }

    #[test]
    fn status_counts_modules_and_lists_the_games() {
        let status = call("engine_status", json!({})).unwrap();
        assert!(status["modules"]["total"].as_u64().unwrap() >= 50);
        assert!(status["modules"]["started"].as_u64().unwrap() > 0);
        // Every game folder is listed; the engine repository itself may hold none.
        let games: Vec<String> = status["games"]
            .as_array()
            .unwrap()
            .iter()
            .map(|game| game.as_str().unwrap().to_string())
            .collect();
        assert_eq!(games, surface().games());
    }

    #[test]
    fn modules_filter_and_detail() {
        let core = call("engine_modules", json!({ "group": "core" })).unwrap();
        let names: Vec<&str> = core["modules"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"ecs"));
        assert!(names.iter().all(|name| !name.contains("render")));
        let ecs = call("engine_module", json!({ "name": "ecs" })).unwrap();
        assert_eq!(ecs["crates"][0], "euc_ecs");
        assert_eq!(ecs["path"], "docs/game-engine/modules/core/ecs.md");
        assert!(ecs["sections"].as_array().unwrap().len() > 5);
        let missing = call("engine_module", json!({ "name": "warp-drive" })).unwrap_err();
        assert!(missing.to_string().contains("Modules: "));
    }

    /// The descriptions and schemas the tools had when they were written by hand.
    #[test]
    fn generated_descriptions_match_the_hand_written_ones() {
        use euc_agent_surface::{unsupported_fields, Permission};
        let by_hand = [
            ToolDesc::new(
                "engine_status",
                "Engine status",
                "Summarises the engine and this project: version, how many modules are started, the games, and the open tasks. Call it first.",
                Permission::CatalogueRead,
            ),
            ToolDesc::new(
                "engine_modules",
                "List engine modules",
                "Lists the engine modules from their specs: group, layer, crates, whether work has started, and the first thing still to do.",
                Permission::CatalogueRead,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "group": { "type": "string", "description": "Only this group, such as `core` or `rendering`." },
                    "started": { "type": "boolean", "description": "Only modules that have (true) or have not (false) been started." }
                },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "engine_module",
                "Read a module",
                "Returns one module's spec summary: crates, phase, the full done and still-to-do status, its sections, and the spec path to read for detail.",
                Permission::CatalogueRead,
            )
            .input(json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "The module name from engine_modules, such as `ecs` or `engine-mcp`." }
                },
                "required": ["name"],
                "additionalProperties": false
            }))
            .example("Example", json!({ "name": "ecs" })),
        ];
        // The output schema is added beside the macro's descriptor (MCP-38).
        let mut tools = surface().tools();
        assert!(tools[0].output.is_some());
        tools[0].output = None;
        // The search tools (MCP-12) came after the hand-written ones, on the macro.
        tools.truncate(3);
        assert_eq!(tools, by_hand);
        for info in [
            StatusArgs::type_info(),
            ModulesArgs::type_info(),
            ModuleArgs::type_info(),
        ] {
            assert!(unsupported_fields(info).is_empty(), "{}", info.name);
        }
    }

    /// MCP-12: the three searches page through hits over the engine checkout's own specs and
    /// crates, and refuse a query with no word in it.
    #[test]
    fn searches_find_specs_decisions_and_symbols() {
        let mut engine = surface();
        let mut call = |tool: &str, args: Value| {
            engine
                .call(tool, Args(&args), &CallContext::new("test"))
                .map(|out| out.value)
        };
        let specs = call(
            "engine_spec_search",
            json!({ "query": "discovery at catalogue scale", "path": "modules/ai-tooling", "limit": 2 }),
        )
        .unwrap();
        assert_eq!(
            specs["results"][0]["heading"],
            "Discovery at catalogue scale"
        );
        assert_eq!(
            specs["results"][0]["anchor"],
            "#discovery-at-catalogue-scale"
        );
        assert!(specs["results"].as_array().unwrap().len() <= 2);
        let decision = call("engine_decision_search", json!({ "query": "EMCP-D7" })).unwrap();
        assert_eq!(decision["total"], 1);
        assert_eq!(decision["results"][0]["id"], "EMCP-D7");
        assert_eq!(decision["next_offset"], Value::Null);
        let symbols = call(
            "engine_symbol_search",
            json!({ "query": "EngineSurface", "kind": "struct", "refresh": true }),
        )
        .unwrap();
        assert_eq!(symbols["results"][0]["crate"], "euc_engine_mcp");
        assert_eq!(
            symbols["results"][0]["path"],
            "engine/crates/ai-tooling/euc_engine_mcp/src/engine.rs"
        );
        let many = call(
            "engine_symbol_search",
            json!({ "query": "new", "kind": "fn", "limit": 3 }),
        )
        .unwrap();
        assert_eq!(many["next_offset"], 3);
        let next = call(
            "engine_symbol_search",
            json!({ "query": "new", "kind": "fn", "limit": 3, "offset": 3 }),
        )
        .unwrap();
        assert_ne!(many["results"][0], next["results"][0]);
        let empty = call("engine_spec_search", json!({ "query": " ;; " })).unwrap_err();
        assert!(matches!(empty, ToolError::InvalidInput { .. }));
        let kind = call(
            "engine_symbol_search",
            json!({ "query": "x", "kind": "macro" }),
        )
        .unwrap_err();
        assert!(kind.to_string().contains("struct"));
    }

    #[test]
    fn sentences_are_short() {
        assert_eq!(first_sentence("One. Two."), "One.");
        assert_eq!(first_sentence("No stop"), "No stop");
        assert_eq!(first_sentence(&"x".repeat(200)).chars().count(), 160);
    }
}
