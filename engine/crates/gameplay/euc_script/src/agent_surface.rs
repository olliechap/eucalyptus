//! `script_*`: compile the project's visual-script graphs, list their errors, and hot-reload them
//! into a script host of the server's own.
//!
//! It lives here behind the `tools` feature (SCRIPT-12); `euc_engine_mcp` registers it.
//!
//! Graphs are `.mgraph` files (`euc_script`). They compile against the engine's nodes and an
//! API of the version the graph names with no host items, since the items a game binds are only
//! known in the game: a `host.*` node reports an unknown item here.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::{
    DiagnosticSite, GraphCompiler, GraphDiagnostic, ScriptApi, ScriptGraph, ScriptHost,
    ScriptModuleId, Severity, GRAPH_EXTENSION,
};
use euc_agent_surface::{
    AgentSurface, Args, CallContext, Permission, ToolDesc, ToolError, ToolOutput,
};
use serde_json::{json, Value};

/// Deepest folder nesting `script_errors` searches.
const MAX_DEPTH: usize = 16;

/// Script tools over the project at `root`.
pub struct ScriptSurface {
    root: PathBuf,
    host: ScriptHost,
    /// Graph path to its module in `host`.
    loaded: BTreeMap<String, ScriptModuleId>,
}

impl ScriptSurface {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            host: ScriptHost::new(),
            loaded: BTreeMap::new(),
        }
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

    fn compile(&self, args: Args<'_>) -> Result<Value, ToolError> {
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
        }
        Ok(out)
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
        vec![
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
        ]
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
}
