//! `script_*`: compile the project's visual-script graphs, list their errors, and hot-reload them
//! into a script host of the server's own.
//!
//! It lives here behind the `tools` feature (SCRIPT-12); `euc_engine_mcp` registers it.
//!
//! `script_emit_rust` (SCRIPT-24) writes a compiled graph as the Rust module the graph back end
//! emits. It is offered only by a surface built [`ScriptSurface::with_emit_tool`], as the engine
//! server builds it (SCRIPT-26); a game's own server may leave it out.
//!
//! Graphs are `.mgraph` files (`euc_script`). They compile against the engine's nodes and an
//! API of the version the graph names with no host items, since the items a game binds are only
//! known in the game: a `host.*` node reports an unknown item here.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use crate::agent_call::CallTool;
use crate::{
    DiagnosticSite, GraphCompiler, GraphDiagnostic, GraphProgram, RustEmit, ScriptApi, ScriptGraph,
    ScriptHost, ScriptModuleId, Severity, EMIT_VERSION, GRAPH_EXTENSION,
};
use euc_agent_surface::session::{session_arg, SessionAccess};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use euc_reflect::TypeRegistry;
use serde_json::{json, Value};

/// Deepest folder nesting `script_errors` searches.
const MAX_DEPTH: usize = 16;

/// Most compiled programs a surface keeps for `script_emit_rust`; the oldest goes first.
const MAX_PROGRAMS: usize = 64;

/// The context type `script_emit_rust` writes for when it is not given one: the engine's
/// script API lends the ECS `World` (SCRIPT-22).
const DEFAULT_CONTEXT: &str = "euc_ecs::World";

/// Script tools over the project at `root`.
pub struct ScriptSurface {
    root: PathBuf,
    host: ScriptHost,
    /// Graph path to its module in `host`.
    loaded: BTreeMap<String, ScriptModuleId>,
    /// Programs `script_compile` compiled, by program id, oldest first, with their graph.
    programs: Vec<(String, String, GraphProgram)>,
    /// Whether `script_emit_rust` is offered.
    emit_tool: bool,
    /// The sessions and registry `script_call` works on, when it is offered.
    call_tool: Option<CallTool>,
}

impl ScriptSurface {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            host: ScriptHost::new(),
            loaded: BTreeMap::new(),
            programs: Vec::new(),
            emit_tool: false,
            call_tool: None,
        }
    }

    /// Also offers `script_call` (SCRIPT-19): calls a `#[script_api(call)]` function in one of
    /// `sessions`, with the session's `World` lent as context. The function is looked up in the
    /// session's own registry, an `Arc<TypeRegistry>` part a game's session holds, or else in
    /// `registry`.
    pub fn with_call_tool(
        mut self,
        sessions: Arc<dyn SessionAccess>,
        registry: Arc<TypeRegistry>,
    ) -> Self {
        self.call_tool = Some(CallTool { sessions, registry });
        self
    }

    /// Also offers `script_emit_rust`: a compiled graph as the Rust module the graph back end
    /// emits (SCRIPT-24).
    pub fn with_emit_tool(mut self) -> Self {
        self.emit_tool = true;
        self
    }

    /// A compiled program's id: its fingerprint, which names the code emitted from it.
    fn program_id(program: &GraphProgram) -> String {
        format!("{:016x}", program.fingerprint())
    }

    /// Keeps `program` for `script_emit_rust`, replacing an earlier copy of the same id.
    fn remember(&mut self, graph: &str, program: GraphProgram) -> String {
        let id = Self::program_id(&program);
        self.programs.retain(|(known, _, _)| *known != id);
        if self.programs.len() >= MAX_PROGRAMS {
            self.programs.remove(0);
        }
        self.programs.push((id.clone(), graph.to_string(), program));
        id
    }

    fn read(&self, relative: &str) -> Result<String, ToolError> {
        let path = Path::new(relative);
        if !path
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
        {
            return Err(ToolError::invalid(
                "/graph",
                "use a path relative to the project root, without `..`",
            ));
        }
        let full = self.root.join(path);
        let (Ok(real), Ok(root)) = (full.canonicalize(), self.root.canonicalize()) else {
            return Err(ToolError::not_found(
                format!("`{relative}`"),
                "Call script_errors to list the project's graphs.",
            ));
        };
        if !real.starts_with(&root) {
            return Err(ToolError::invalid(
                "/graph",
                "the path leaves the project root",
            ));
        }
        fs::read_to_string(&full).map_err(|e| ToolError::failed(format!("{relative}: {e}")))
    }

    /// Parses a graph file, or gives the parse failure as a graph-level diagnostic.
    fn parse(&self, path: &str) -> Result<Result<ScriptGraph, String>, ToolError> {
        let text = self.read(path)?;
        Ok(ScriptGraph::load(path, &text).map_err(|e| e.to_string()))
    }

    fn compile(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let path = args.required_str("graph")?;
        let graph = match self.parse(path)? {
            Ok(graph) => graph,
            Err(message) => {
                return Ok(json!({
                    "graph": path,
                    "ok": false,
                    "diagnostics": [{ "severity": "error", "site": "graph", "message": message }],
                }))
            }
        };
        let api = ScriptApi::new(graph.api_version);
        let diags = GraphCompiler::diagnostics(&graph, &api);
        let ok = !diags.iter().any(|d| d.severity == Severity::Error);
        let mut out = json!({
            "graph": path,
            "ok": ok,
            "nodes": graph.nodes.len(),
            "diagnostics": diags.iter().map(diagnostic_json).collect::<Vec<_>>(),
        });
        if ok && let Ok(program) = GraphCompiler::compile(&graph, &api) {
            out["entries"] = json!(program.entries.len());
            out["blocks"] = json!(program.blocks.len());
            out["host_items"] = json!(program.host_items);
            out["program_id"] = json!(self.remember(path, program));
        }
        Ok(out)
    }

    /// `script_emit_rust`: the Rust module for a program `script_compile` gave an id, or for a
    /// graph file compiled now.
    fn emit_rust(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let (graph, program) = match (args.str("program_id"), args.str("graph")) {
            (Some(id), None) => {
                let Some((_, graph, program)) =
                    self.programs.iter().find(|(known, _, _)| known == id)
                else {
                    return Err(ToolError::not_found(
                        format!("program `{id}`"),
                        "Call script_compile on the graph to get its program_id, or pass `graph`.",
                    ));
                };
                (graph.clone(), program.clone())
            }
            (None, Some(path)) => {
                let graph = self
                    .parse(path)?
                    .map_err(|message| ToolError::invalid("/graph", message))?;
                let program = GraphCompiler::compile(&graph, &ScriptApi::new(graph.api_version))
                    .map_err(|diags| {
                        let first = diags
                            .iter()
                            .find(|d| d.severity == Severity::Error)
                            .map(ToString::to_string)
                            .unwrap_or_default();
                        ToolError::failed(format!(
                            "{path} does not compile: {first}. Call script_compile for every diagnostic."
                        ))
                    })?;
                self.remember(path, program.clone());
                (path.to_string(), program)
            }
            _ => {
                return Err(ToolError::invalid(
                    "",
                    "pass exactly one of `program_id` (from script_compile) and `graph`",
                ))
            }
        };
        let module = match args.str("name") {
            Some(name) if is_module_name(name) => name.to_string(),
            Some(_) => {
                return Err(ToolError::invalid(
                    "/name",
                    "use lowercase letters, digits and `_`, starting with a letter",
                ))
            }
            None => module_name_of(&graph),
        };
        let context = args.str("context").unwrap_or(DEFAULT_CONTEXT);
        let options = RustEmit::new(&module, context);
        let source = GraphCompiler::emit_rust(&program, &options);
        Ok(json!({
            "program_id": Self::program_id(&program),
            "graph": graph,
            "module": module,
            "context": context,
            "fingerprint": format!("{:#018x}", program.fingerprint()),
            "emit_version": EMIT_VERSION,
            "lines": source.lines().count(),
            "source": source,
        }))
    }

    fn errors(&self, args: Args<'_>) -> Result<Value, ToolError> {
        let dir = args.str("dir").unwrap_or("content");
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
                } else if path.extension().is_some_and(|e| e == GRAPH_EXTENSION) {
                    out.push(path);
                }
            }
        }
        if Path::new(dir)
            .components()
            .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
        {
            return Err(ToolError::invalid(
                "/dir",
                "use a folder inside the project, without `..`",
            ));
        }
        let mut files = Vec::new();
        walk(&self.root.join(dir), 0, &mut files);
        files.sort();
        let mut graphs = Vec::new();
        for file in files {
            let Ok(rel) = file.strip_prefix(&self.root) else {
                continue;
            };
            let rel = rel.to_string_lossy().replace('\\', "/");
            let diags: Vec<Value> = match self.parse(&rel)? {
                Ok(graph) => GraphCompiler::diagnostics(&graph, &ScriptApi::new(graph.api_version))
                    .iter()
                    .map(diagnostic_json)
                    .collect(),
                Err(message) => {
                    vec![json!({ "severity": "error", "site": "graph", "message": message })]
                }
            };
            let errors = diags.iter().filter(|d| d["severity"] == "error").count();
            graphs.push(json!({ "graph": rel, "errors": errors, "diagnostics": diags }));
        }
        let failing = graphs.iter().filter(|g| g["errors"] != 0).count();
        Ok(json!({ "graphs": graphs, "failing": failing }))
    }

    fn reload(&mut self, args: Args<'_>) -> Result<Value, ToolError> {
        let path = args.required_str("graph")?.to_string();
        let graph = self
            .parse(&path)?
            .map_err(|message| ToolError::invalid("/graph", message))?;
        let program = GraphCompiler::compile(&graph, &ScriptApi::new(graph.api_version)).map_err(
            |diags| {
                let first = diags
                    .iter()
                    .find(|d| d.severity == Severity::Error)
                    .map(ToString::to_string)
                    .unwrap_or_default();
                ToolError::failed(format!(
                    "{path} does not compile: {first}. Call script_compile for every diagnostic."
                ))
            },
        )?;
        let (asked, running) = self.host.graph_backend();
        let backend = json!({ "asked": format!("{asked:?}"), "running": format!("{running:?}") });
        match self.loaded.get(&path).copied() {
            Some(id) => {
                let report = self
                    .host
                    .reload_graph(id, &program)
                    .map_err(|e| ToolError::failed(e.to_string()))?;
                let version = self.host.modules().find(|m| m.id == id).map(|m| m.version);
                Ok(json!({
                    "graph": path,
                    "module": id.0,
                    "reloaded": true,
                    "version": version,
                    "kept": report.kept,
                    "migrated": report.migrated,
                    "reset": report.reset,
                    "added": report.added,
                    "dropped": report.dropped,
                    "node_states_kept": report.node_states_kept,
                    "backend": backend,
                }))
            }
            None => {
                let id = self
                    .host
                    .load_graph_named(&path, &program)
                    .map_err(|e| ToolError::failed(e.to_string()))?;
                self.loaded.insert(path.clone(), id);
                Ok(
                    json!({ "graph": path, "module": id.0, "reloaded": false, "version": 1, "backend": backend }),
                )
            }
        }
    }
}

/// A Rust module name: `[a-z][a-z0-9_]*`.
fn is_module_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// The module name for a graph file: its stem in lower case, with `_` for anything else, and a
/// `graph_` prefix where it would not start with a letter.
fn module_name_of(path: &str) -> String {
    let stem = Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if is_module_name(&name) {
        name
    } else {
        format!("graph_{name}")
    }
}

fn diagnostic_json(d: &GraphDiagnostic) -> Value {
    let severity = match d.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
    };
    let site = match d.site() {
        DiagnosticSite::Graph => "graph",
        DiagnosticSite::Variable(_) => "variable",
        DiagnosticSite::Node(_) => "node",
        DiagnosticSite::Pin(..) => "pin",
    };
    json!({
        "severity": severity,
        "site": site,
        "node": d.node.map(|n| n.0),
        "pin": d.pin.as_ref().map(|p| p.0.clone()),
        "variable": d.variable,
        "message": d.message,
    })
}

impl AgentSurface for ScriptSurface {
    fn namespace(&self) -> &'static str {
        "script"
    }

    fn summary(&self) -> &'static str {
        "Compile the project's visual-script graphs (.mgraph), list their errors by node and pin, and hot-reload a graph into the server's script host."
    }

    fn tools(&self) -> Vec<ToolDesc> {
        let graph = json!({
            "type": "object",
            "properties": { "graph": { "type": "string", "minLength": 1, "description": "A .mgraph file relative to the project root." } },
            "required": ["graph"],
            "additionalProperties": false
        });
        let mut tools = vec![
            ToolDesc::new(
                "script_compile",
                "Compile a graph",
                "Type-checks a graph and lowers it. Returns every error and warning with the node, pin or variable it is about (graph-level problems name none), and the entry and block counts when it compiles. Host items a game binds are not known here.",
                Permission::AssetRead,
            )
            .example("Compile a graph", serde_json::json!({"graph": "content/scripts/door.mgraph"}))
            .input(graph.clone()),
            ToolDesc::new(
                "script_errors",
                "List graph errors",
                "Checks every .mgraph file under a folder and lists each with its error count and diagnostics.",
                Permission::AssetRead,
            )
            .output(serde_json::json!({"type": "object", "properties": {"failing": {"type": "integer"}, "graphs": {"type": "array"}}, "required": ["failing", "graphs"]}))
            .input(json!({
                "type": "object",
                "properties": { "dir": { "type": "string", "default": "content", "description": "Folder relative to the project root." } },
                "additionalProperties": false
            })),
            ToolDesc::new(
                "script_reload",
                "Hot-reload a graph",
                "Compiles a graph and loads it into the server's script host, or swaps the running copy, keeping variables whose names and types match. Returns what carried over and the back end graphs run on.",
                Permission::WorldWrite,
            )
            .example("Reload a graph", serde_json::json!({"graph": "content/scripts/door.mgraph"}))
            .input(graph),
        ];
        if self.call_tool.is_some() {
            tools.push(
                ToolDesc::new(
                    "script_call",
                    "Call a script API function",
                    "Calls a function of the script API marked `call` in a headless session, with the session's world lent as its host context. Name it by path (or a unique last segment) or by id, as schema_read lists them; pass its arguments as an object keyed by parameter name or an array in order, each built by the parameter's type (a struct from an object, an enum from its variant name or {variant, payload}). Returns the result as JSON, or ok false with the call error. Internal functions are refused unless the session's `script.call.allow_internal` setting is on.",
                    Permission::WorldWrite,
                )
                .example(
                    "Read the wind at a point",
                    json!({"session": "s1", "function": "euc_weather::wind::speed", "args": {"position": {"x": 0.0, "y": 0.0, "z": 0.0}, "altitude_m": 10.0}}),
                )
                .output(json!({"type": "object", "properties": {"function": {"type": "string"}, "id": {"type": "string"}, "signature": {"type": "string"}, "ok": {"type": "boolean"}, "result": {}, "error": {"type": "object"}}, "required": ["function", "id", "signature", "ok"]}))
                .input(json!({
                    "type": "object",
                    "properties": {
                        "session": session_arg(),
                        "function": { "type": "string", "minLength": 1, "description": "The function's path, or the last segment of exactly one path." },
                        "id": { "type": "string", "minLength": 1, "description": "The function's id, 16 hex digits, as schema_read lists it." },
                        "args": { "type": ["object", "array"], "description": "The arguments: an object keyed by parameter name, or an array in parameter order." }
                    },
                    "required": ["session"],
                    "additionalProperties": false
                })),
            );
        }
        if self.emit_tool {
            tools.push(
                ToolDesc::new(
                    "script_emit_rust",
                    "Emit a graph as Rust",
                    "Writes a compiled graph as the Rust module the graph back end emits for shipping: a function per block, each op naming its node, and the program fingerprint the host checks before it runs the code. Pass the program_id script_compile returned, or a graph to compile now. Host items a game binds are not known here, so none is called directly.",
                    Permission::AssetRead,
                )
                .example("Emit a compiled graph", serde_json::json!({"graph": "content/scripts/door.mgraph"}))
                .input(json!({
                    "type": "object",
                    "properties": {
                        "program_id": { "type": "string", "minLength": 1, "description": "The program_id script_compile returned." },
                        "graph": { "type": "string", "minLength": 1, "description": "A .mgraph file relative to the project root, compiled now." },
                        "name": { "type": "string", "minLength": 1, "description": "The module name; the graph file's stem by default." },
                        "context": { "type": "string", "minLength": 1, "default": DEFAULT_CONTEXT, "description": "The host context type, as a Rust path." }
                    },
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
            "script_compile" => self.compile(args),
            "script_errors" => self.errors(args),
            "script_reload" => self.reload(args),
            "script_emit_rust" if self.emit_tool => self.emit_rust(args),
            "script_call" => match &self.call_tool {
                Some(call) => call.call(args),
                None => Err(ToolError::failed("`script_call` is not offered here")),
            },
            _ => Err(ToolError::failed(format!("`{tool}` has no handler"))),
        }
        .map(ToolOutput::new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ApiVersion, Literal, PinType};
    use euc_agent_surface::{Grants, Registry};

    fn good() -> String {
        let mut g = ScriptGraph::new(ApiVersion::new(1, 0));
        g.add_variable("count", PinType::Int, Some(Literal::Int(0)));
        let tick = g.add("event.tick");
        let set = g.add_with("var.set", &[("name", Literal::Text("count".into()))]);
        g.connect(tick, "then", set, "in");
        g.to_ron().unwrap()
    }

    fn bad() -> String {
        let mut g = ScriptGraph::new(ApiVersion::new(1, 0));
        g.add_variable("speed", PinType::Exec, None);
        let tick = g.add("event.tick");
        let branch = g.add("flow.branch");
        g.connect(tick, "later", branch, "in");
        g.to_ron().unwrap()
    }

    fn project(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("euc_script_mcp_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("content/scripts")).unwrap();
        fs::write(root.join("content/scripts/good.mgraph"), good()).unwrap();
        fs::write(root.join("content/scripts/bad.mgraph"), bad()).unwrap();
        fs::write(root.join("content/scripts/junk.mgraph"), "not ron").unwrap();
        root
    }

    fn call(registry: &mut Registry, tool: &str, args: Value) -> Result<Value, ToolError> {
        registry
            .call(tool, &args, &CallContext::new("test"))
            .map(|out| out.value)
    }

    #[test]
    fn compile_and_errors_name_nodes_pins_and_variables() {
        let root = project("compile");
        let mut reg = Registry::new(Grants::only([Permission::AssetRead]));
        reg.register(ScriptSurface::new(&root)).unwrap();
        let good = call(
            &mut reg,
            "script_compile",
            json!({ "graph": "content/scripts/good.mgraph" }),
        )
        .unwrap();
        assert_eq!(good["ok"], true, "{good}");
        assert!(good["entries"].as_u64().unwrap() >= 1);
        let bad = call(
            &mut reg,
            "script_compile",
            json!({ "graph": "content/scripts/bad.mgraph" }),
        )
        .unwrap();
        assert_eq!(bad["ok"], false);
        let diags = bad["diagnostics"].as_array().unwrap();
        assert!(
            diags
                .iter()
                .any(|d| d["site"] == "variable" && d["variable"] == "speed"),
            "{bad}"
        );
        assert!(
            diags
                .iter()
                .any(|d| d["site"] == "pin" && d["pin"] == "later"),
            "{bad}"
        );
        let all = call(&mut reg, "script_errors", json!({})).unwrap();
        assert_eq!(all["graphs"].as_array().unwrap().len(), 3);
        assert_eq!(all["failing"], 2, "{all}");
        let junk = all["graphs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["graph"] == "content/scripts/junk.mgraph")
            .unwrap();
        assert_eq!(junk["diagnostics"][0]["site"], "graph");
        assert!(call(
            &mut reg,
            "script_compile",
            json!({ "graph": "../x.mgraph" })
        )
        .is_err());
        // Reloading changes the host, so it needs world.write.
        assert!(call(
            &mut reg,
            "script_reload",
            json!({ "graph": "content/scripts/good.mgraph" })
        )
        .is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reload_loads_then_swaps_keeping_variables() {
        let root = project("reload");
        let mut reg = Registry::new(Grants::all());
        reg.register(ScriptSurface::new(&root)).unwrap();
        let args = json!({ "graph": "content/scripts/good.mgraph" });
        let first = call(&mut reg, "script_reload", args.clone()).unwrap();
        assert_eq!(first["reloaded"], false);
        let second = call(&mut reg, "script_reload", args).unwrap();
        assert_eq!(second["reloaded"], true, "{second}");
        assert_eq!(second["module"], first["module"]);
        assert_eq!(second["kept"], json!(["count"]));
        assert_eq!(second["backend"]["running"], "Interpreter");
        assert!(call(
            &mut reg,
            "script_reload",
            json!({ "graph": "content/scripts/bad.mgraph" })
        )
        .is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn emit_rust_is_offered_only_when_asked_for() {
        let root = project("emit_offer");
        let plain = ScriptSurface::new(&root);
        assert!(plain.tools().iter().all(|t| t.name != "script_emit_rust"));
        let names: Vec<String> = ScriptSurface::new(&root)
            .with_emit_tool()
            .tools()
            .iter()
            .map(|t| t.name.to_string())
            .collect();
        assert_eq!(
            names,
            [
                "script_compile",
                "script_errors",
                "script_reload",
                "script_emit_rust"
            ]
        );
        let mut reg = Registry::new(Grants::only([Permission::AssetRead]));
        reg.register(ScriptSurface::new(&root)).unwrap();
        assert!(call(
            &mut reg,
            "script_emit_rust",
            json!({ "graph": "content/scripts/good.mgraph" })
        )
        .is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn emit_rust_writes_the_program_script_compile_named() {
        let root = project("emit");
        let mut reg = Registry::new(Grants::only([Permission::AssetRead]));
        reg.register(ScriptSurface::new(&root).with_emit_tool())
            .unwrap();
        let graph = json!({ "graph": "content/scripts/good.mgraph" });
        let compiled = call(&mut reg, "script_compile", graph.clone()).unwrap();
        let id = compiled["program_id"].as_str().unwrap().to_string();
        let by_id = call(&mut reg, "script_emit_rust", json!({ "program_id": id })).unwrap();
        assert_eq!(by_id["graph"], "content/scripts/good.mgraph");
        assert_eq!(by_id["module"], "good");
        assert_eq!(by_id["context"], DEFAULT_CONTEXT);
        assert_eq!(by_id["emit_version"], EMIT_VERSION);
        let source = by_id["source"].as_str().unwrap();
        assert!(source.contains("#![forbid(unsafe_code)]"), "{source}");
        assert!(
            source.contains(&format!("pub const FINGERPRINT: u64 = 0x{id};")),
            "{source}"
        );
        // The same program from the file gives the same text; a name and context are used.
        let by_graph = call(&mut reg, "script_emit_rust", graph).unwrap();
        assert_eq!(by_graph["source"], by_id["source"]);
        assert_eq!(by_graph["program_id"], by_id["program_id"]);
        let named = call(
            &mut reg,
            "script_emit_rust",
            json!({ "program_id": id, "name": "door", "context": "crate::GameCtx" }),
        )
        .unwrap();
        let named_source = named["source"].as_str().unwrap();
        assert!(
            named_source.contains("CompiledGraph<crate::GameCtx>"),
            "{named_source}"
        );
        assert!(named_source.contains("\"door\""), "{named_source}");
        // Refusals: an unknown id, both or neither input, a bad name, a graph that fails.
        assert!(call(&mut reg, "script_emit_rust", json!({ "program_id": "00" })).is_err());
        assert!(call(&mut reg, "script_emit_rust", json!({})).is_err());
        assert!(call(
            &mut reg,
            "script_emit_rust",
            json!({ "program_id": id, "graph": "content/scripts/good.mgraph" })
        )
        .is_err());
        assert!(call(
            &mut reg,
            "script_emit_rust",
            json!({ "program_id": id, "name": "Door" })
        )
        .is_err());
        assert!(call(
            &mut reg,
            "script_emit_rust",
            json!({ "graph": "content/scripts/bad.mgraph" })
        )
        .is_err());
        assert_eq!(module_name_of("content/9 Lives.mgraph"), "graph_9_lives");
        let _ = fs::remove_dir_all(&root);
    }
}
