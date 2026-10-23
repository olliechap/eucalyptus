//! `eucalyptus-mcp`: the engine's MCP server, and a command line over the same tools.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use euc_agent_surface::{AuditLog, CallContext, Grants, Permission, Registry, TokenVerifier};
use euc_agents::{Harness, HARNESSES};
use euc_engine_mcp::{
    load_audit_settings, serve_registry, DevIssuer, McpServer, StudioWatch, TokenSettings,
};

const USAGE: &str = "\
eucalyptus-mcp: the Eucalyptus engine's tools for agents

Usage:
  eucalyptus-mcp serve [--root DIR] [--read-only] [TOKEN]   Serve MCP over stdio. Harnesses run this.
  eucalyptus-mcp tools [--root DIR] [--read-only] [TOKEN]   List the tools.
  eucalyptus-mcp call TOOL [JSON] [--root DIR] [TOKEN]      Run one tool and print its result.
  eucalyptus-mcp setup HARNESS [--root DIR]                 Print the config that connects a harness.
  eucalyptus-mcp audit-verify [--root DIR] [--key HEX]      Check the audit log's hash chain and seals.

TOKEN runs every call under a capability token:
  --task ID [--grant SCOPES]        Make a key for this run and a token for task ID. SCOPES is a
                                    comma list such as catalogue.read,asset.read (default: all the
                                    server grants). Lifetime and quotas: config/engine-mcp.ron.
  --token-key HEX [--token TOKEN]   Check tokens from the issuer with this public key. Without
                                    --token, the client sends one in initialize _meta as
                                    eucalyptus/token.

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
    let audit_key = take_value(&mut args, "--key");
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
    let auth = TokenArgs {
        task: take_value(&mut args, "--task"),
        grant: take_value(&mut args, "--grant"),
        key: take_value(&mut args, "--token-key").or(audit_key),
        token: take_value(&mut args, "--token"),
    };
    let result = match args.first().map(String::as_str) {
        Some("serve") => serve(&root, grants, &auth),
        Some("tools") => tools(&root, grants, &auth),
        Some("call") => call(&root, grants, &auth, args.get(1), args.get(2)),
        Some("setup") => setup(&root, args.get(1)),
        Some("audit-verify") => audit_verify(&root, auth.key.as_deref()),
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

/// How calls are authorised: by the server's grants alone, or under a capability token.
struct TokenArgs {
    task: Option<String>,
    grant: Option<String>,
    key: Option<String>,
    token: Option<String>,
}

/// The served registry, with a token verifier and token when the arguments ask for one.
fn registry(root: &Path, grants: Grants, auth: &TokenArgs) -> Result<Registry, String> {
    let mut registry = serve_registry(root, grants.clone()).map_err(|err| err.to_string())?;
    // Seals the audit segments this run closes, with a key that lives only as long as the run.
    if let Some(audit) = registry.audit().cloned() {
        let sealer = DevIssuer::generate()?;
        let key: String = sealer
            .verifier()
            .key()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        eprintln!("eucalyptus-mcp: audit segments sealed with key {key}");
        registry = registry.with_audit(audit.with_signer(std::sync::Arc::new(sealer)));
    }
    match (&auth.task, &auth.key) {
        (None, None) => {
            if auth.token.is_some() || auth.grant.is_some() {
                return Err("--token needs --token-key, and --grant needs --task".into());
            }
            Ok(registry)
        }
        (Some(_), Some(_)) => Err("use --task or --token-key, not both".into()),
        (Some(task), None) => {
            let scopes = match &auth.grant {
                Some(list) => parse_scopes(list)?,
                None => grants,
            };
            let issuer = DevIssuer::generate()?;
            let settings = TokenSettings::load(root);
            let (token, claims) = issuer.issue(task, "eucalyptus-mcp", scopes, settings)?;
            let mut registry = registry.with_token_verifier(issuer.verifier());
            registry
                .present_token(&token)
                .map_err(|err| err.to_string())?;
            let scopes: Vec<&str> = claims.scopes.iter().map(Permission::as_str).collect();
            eprintln!(
                "eucalyptus-mcp: token {} for task {task}: {}; expires in {} s",
                claims.id_hex(),
                scopes.join(", "),
                settings.ttl_s
            );
            Ok(registry)
        }
        (None, Some(key)) => {
            let verifier = TokenVerifier::from_hex(key)
                .ok_or("--token-key needs a 64-digit hex ed25519 public key")?;
            let mut registry = registry.with_token_verifier(verifier);
            if let Some(token) = &auth.token {
                registry
                    .present_token(token)
                    .map_err(|err| err.to_string())?;
            }
            Ok(registry)
        }
    }
}

fn parse_scopes(list: &str) -> Result<Grants, String> {
    let mut scopes = Vec::new();
    for name in list
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        let known: Vec<&str> = Permission::ALL.iter().map(|p| p.as_str()).collect();
        scopes.push(
            Permission::parse(name)
                .ok_or_else(|| format!("unknown scope `{name}`; known: {}", known.join(", ")))?,
        );
    }
    Ok(Grants::only(scopes))
}

fn serve(root: &Path, grants: Grants, auth: &TokenArgs) -> Result<(), String> {
    let read_only = !grants.allows(Permission::EditorDrive);
    let registry = registry(root, grants, auth)?;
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

fn tools(root: &Path, grants: Grants, auth: &TokenArgs) -> Result<(), String> {
    let registry = registry(root, grants, auth)?;
    for tool in registry.tools() {
        let marker = if registry.permits(tool.permission) {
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
    auth: &TokenArgs,
    tool: Option<&String>,
    json: Option<&String>,
) -> Result<(), String> {
    let tool = tool.ok_or("call needs a tool name; run `eucalyptus-mcp tools`")?;
    let args: serde_json::Value = match json {
        Some(text) => serde_json::from_str(text).map_err(|err| format!("arguments: {err}"))?,
        None => serde_json::json!({}),
    };
    let mut registry = registry(root, grants, auth)?;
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

/// Checks the audit chain; `key` (from `--token-key` or `--key`) must have sealed every segment.
fn audit_verify(root: &Path, key: Option<&str>) -> Result<(), String> {
    let key = match key {
        Some(hex) => Some(
            TokenVerifier::from_hex(hex)
                .ok_or("--key needs a 64-digit hex ed25519 public key")?
                .key(),
        ),
        None => None,
    };
    let log = AuditLog::for_project(root).with_settings(load_audit_settings(root));
    let report = log.verify(key.as_ref());
    println!(
        "{} entries in {} segments ({} from before chaining)",
        report.entries, report.segments, report.legacy_segments
    );
    for problem in &report.problems {
        println!("  {problem:?}");
    }
    if report.is_clean() {
        Ok(())
    } else {
        Err(format!(
            "{} problems in the audit log",
            report.problems.len()
        ))
    }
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
