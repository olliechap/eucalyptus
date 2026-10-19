//! `eucalyptus-mcp`: the engine's MCP server, and a command line over the same tools.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use euc_agent_surface::{CallContext, Grants};
use euc_agents::{Harness, HARNESSES};
use euc_engine_mcp::{serve_registry, McpServer, StudioWatch};

const USAGE: &str = "\
eucalyptus-mcp: the Eucalyptus engine's tools for agents

Usage:
  eucalyptus-mcp serve [--root DIR] [--read-only]   Serve MCP over stdio. Harnesses run this.
  eucalyptus-mcp tools [--root DIR] [--read-only]   List the tools.
  eucalyptus-mcp call TOOL [JSON] [--root DIR]      Run one tool and print its result.
  eucalyptus-mcp setup HARNESS [--root DIR]         Print the config that connects a harness.

--root is the project folder (default: the current folder).
--read-only hides tools that change the project, such as tasks_update, and every
editor_* tool of a running studio.
While a person's studio serves the project (Agents > Let agents drive this studio),
its editor_* tools are listed and called through DIR/.eucalyptus/studio/.
Images from `call` are saved under DIR/.eucalyptus/captures/.
Setup guide: docs/agents.md
";

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let root = take_value(&mut args, "--root").unwrap_or_else(|| ".".into());
    let root = tidy(
        PathBuf::from(&root)
            .canonicalize()
            .unwrap_or_else(|_| root.into()),
    );
    let grants = if take_flag(&mut args, "--read-only") {
        Grants::read_only()
    } else {
        Grants::all()
    };
    let result = match args.first().map(String::as_str) {
        Some("serve") => serve(&root, grants),
        Some("tools") => tools(&root, grants),
        Some("call") => call(&root, grants, args.get(1), args.get(2)),
        Some("setup") => setup(&root, args.get(1)),
        None | Some("help" | "--help" | "-h") => {
            print!("{USAGE}");
            Ok(())
        }
        Some(other) => Err(format!("unknown command `{other}`\n\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("eucalyptus-mcp: {message}");
            ExitCode::FAILURE
        }
    }
}

fn serve(root: &Path, grants: Grants) -> Result<(), String> {
    let read_only = !grants.allows(euc_agent_surface::Permission::EditorDrive);
    let registry = serve_registry(root, grants).map_err(|err| err.to_string())?;
    eprintln!(
        "eucalyptus-mcp: serving {} with {} tools over stdio",
        root.display(),
        registry.allowed_tools().len()
    );
    let mut watch = StudioWatch::new(root, read_only);
    McpServer::new(registry)
        .serve_stdio_watching(move |client| watch.tick(client))
        .map_err(|err| format!("stdio: {err}"))
}

fn tools(root: &Path, grants: Grants) -> Result<(), String> {
    let registry = serve_registry(root, grants).map_err(|err| err.to_string())?;
    for tool in registry.tools() {
        let marker = if registry.grants().allows(tool.permission) {
            ""
        } else {
            "  (not granted)"
        };
        println!(
            "{:<20} {:<15} {}{marker}",
            tool.name,
            tool.permission.as_str(),
            tool.title
        );
    }
    Ok(())
}

fn call(
    root: &Path,
    grants: Grants,
    tool: Option<&String>,
    json: Option<&String>,
) -> Result<(), String> {
    let tool = tool.ok_or("call needs a tool name; run `eucalyptus-mcp tools`")?;
    let args: serde_json::Value = match json {
        Some(text) => serde_json::from_str(text).map_err(|err| format!("arguments: {err}"))?,
        None => serde_json::json!({}),
    };
    let mut registry = serve_registry(root, grants).map_err(|err| err.to_string())?;
    let output = registry
        .call(tool, &args, &CallContext::new("cli"))
        .map_err(|err| err.to_string())?;
    println!(
        "{}",
        serde_json::to_string_pretty(&output.value).unwrap_or_default()
    );
    if !output.images.is_empty() {
        let dir = root.join(".eucalyptus/captures");
        fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|since| since.as_millis())
            .unwrap_or(0);
        for (index, image) in output.images.iter().enumerate() {
            let path = dir.join(format!("{tool}-{stamp}-{index}.png"));
            fs::write(&path, &image.bytes).map_err(|err| err.to_string())?;
            eprintln!("image saved to {}", path.display());
        }
    }
    Ok(())
}

fn setup(root: &Path, harness: Option<&String>) -> Result<(), String> {
    let ids: Vec<&str> = HARNESSES.iter().map(|harness| harness.id).collect();
    let id = harness.ok_or_else(|| format!("setup needs a harness: {}", ids.join(", ")))?;
    let harness = Harness::find(id)
        .ok_or_else(|| format!("unknown harness `{id}`; known: {}", ids.join(", ")))?;
    if harness.ships_config {
        eprintln!(
            "{} is already set up: this repository ships {}.",
            harness.name, harness.config_file
        );
    } else {
        eprintln!("Add this to {}:", harness.config_file);
    }
    print!("{}", harness.config_snippet(root));
    Ok(())
}

fn take_value(args: &mut Vec<String>, flag: &str) -> Option<String> {
    let at = args.iter().position(|arg| arg == flag)?;
    args.remove(at);
    (at < args.len()).then(|| args.remove(at))
}

fn take_flag(args: &mut Vec<String>, flag: &str) -> bool {
    let before = args.len();
    args.retain(|arg| arg != flag);
    args.len() != before
}

/// Drops the `\\?\` prefix Windows adds to canonical paths, so paths read normally.
fn tidy(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|text| text.strip_prefix(r"\\?\")) {
        Some(plain) => PathBuf::from(plain),
        None => path,
    }
}
