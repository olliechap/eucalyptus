//! `eucalyptus-mcp`: the engine's MCP server, and a command line over the same tools.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use euc_agent_surface::{
    AuditLog, CallContext, Grants, Permission, Registry, TokenLedger, TokenVerifier,
};
use euc_agents::{Harness, HARNESSES};
use euc_engine_mcp::{
    engine_registry, http_bind, http_session_idle_s, load_audit_settings, process_registry,
    replay_calls, replay_grants, replay_open, serve_registry_with, DevIssuer, HttpAuth, HttpServer,
    McpServer, ProcessConfig, StudioWatch, TokenSettings, HTTP_PATH,
};

// Counts every allocation by tag, so `mem_report` and `mem_leak_diff` see the server's memory.
#[global_allocator]
static GLOBAL: euc_memory::EucAllocator = euc_memory::EucAllocator::new();

const USAGE: &str = "\
eucalyptus-mcp: the Eucalyptus engine's tools for agents

Usage:
  eucalyptus-mcp serve [--root DIR] [--read-only] [TOKEN]   Serve MCP over stdio. Harnesses run this.
      [--profile ID]                                        List only tool profile ID's tools (and the
                                                            surface_* ones); surface_profiles lists them.
      [--http [ADDR]]                                       Serve streamable HTTP at ADDR/mcp instead
                                                            (default: mcp.http_bind). Loopback only,
                                                            unless every client presents its own
                                                            token (--token-key with no --token).
  eucalyptus-mcp tools [--root DIR] [--read-only] [TOKEN]   List the tools.
  eucalyptus-mcp call TOOL [JSON] [--root DIR] [TOKEN]      Run one tool and print its result.
  eucalyptus-mcp setup HARNESS [--root DIR]                 Print the config that connects a harness.
  eucalyptus-mcp audit-verify [--root DIR] [--key HEX]      Check the audit log's hash chain and seals.
  eucalyptus-mcp catalogue [--root DIR] [--out FILE]        Write the tool catalogue as JSON (stdout
                                                            without --out), for search and DocFreshness.
  eucalyptus-mcp replay FILE [--root DIR] [--plugin LIB]    Replay a session_call_log result on a fresh
                                                            session (a process session running LIB with
                                                            --plugin) and check it ends with the same hash.

TOKEN runs every call under a capability token:
  --task ID [--grant SCOPES]        Make a key for this run and a token for task ID. SCOPES is a
                                    comma list such as catalogue.read,asset.read (default: all the
                                    server grants). Lifetime and quotas: config/engine-mcp.ron.
  --token-key HEX [--token TOKEN]   Check tokens from the issuer with this public key. Without
                                    --token, the client sends one in initialize _meta as
                                    eucalyptus/token.

Over HTTP:
  No TOKEN, --task, or --token-key with --token: no client presents anything, so anyone who can
  reach the port has the server's grants. Loopback only; never forward the port.
  --token-key with no --token: every client sends its own token as `Authorization: Bearer` on
  initialize. For use from another machine, run this way, preferably on loopback behind a
  tunnel you set up (SSH or WireGuard).
  This server has no TLS. On an address other than loopback, the client's token and every
  session id cross the network in clear: anyone on the path can take the token and use it,
  against any server that trusts its key, until it expires (mcp.token_ttl_s). Bind beyond
  loopback only on a network you trust, with a short token lifetime. Anyone who can reach the
  port can also stall the server, which answers one request at a time.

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
    let out = take_value(&mut args, "--out");
    let plugin = take_value(&mut args, "--plugin").map(PathBuf::from);
    let profile = take_value(&mut args, "--profile");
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
    // `--http` with an address after it, or alone for `mcp.http_bind`.
    let http = args.iter().position(|arg| arg == "--http").map(|at| {
        args.remove(at);
        (at < args.len() && !args[at].starts_with('-')).then(|| args.remove(at))
    });
    let result = match args.first().map(String::as_str) {
        Some("serve") => serve(&root, grants, &auth, http, profile),
        Some("tools") => tools(&root, grants, &auth),
        Some("call") => call(&root, grants, &auth, args.get(1), args.get(2)),
        Some("setup") => setup(&root, args.get(1)),
        Some("audit-verify") => audit_verify(&root, auth.key.as_deref()),
        Some("catalogue") => catalogue(&root, out.as_deref()),
        Some("replay") => replay(&root, plugin, args.get(1)),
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

/// Writes the catalogue of the tools every project serves (the studio's `editor_*` tools come
/// and go with a studio, so they are left out).
fn catalogue(root: &Path, out: Option<&str>) -> Result<(), String> {
    let catalogue = euc_engine_mcp::export_catalogue(root).map_err(|e| e.to_string())?;
    let mut text = serde_json::to_string_pretty(&catalogue).map_err(|e| e.to_string())?;
    text.push('\n');
    match out {
        Some(path) => fs::write(path, text).map_err(|e| format!("{path}: {e}")),
        None => {
            print!("{text}");
            Ok(())
        }
    }
}

/// Replays a call log saved from `session_call_log`, under [`replay_grants`] alone: the log is a
/// file from anywhere, and it names the tools to run.
fn replay(root: &Path, plugin: Option<PathBuf>, file: Option<&String>) -> Result<(), String> {
    let file = file.ok_or("replay needs a file holding a session_call_log result")?;
    let text = fs::read_to_string(file).map_err(|err| format!("{file}: {err}"))?;
    let log: serde_json::Value =
        serde_json::from_str(&text).map_err(|err| format!("{file}: {err}"))?;
    // A game plugin runs only in a process session, which keeps the allocator the plugin uses.
    let (mut registry, open) = match plugin {
        Some(plugin) => {
            let processes = ProcessConfig::for_server(root)
                .ok_or("--plugin needs eucalyptus-session, built beside eucalyptus-mcp")?;
            let registry = process_registry(root, replay_grants(&log), processes)
                .map_err(|err| err.to_string())?;
            (registry, replay_open(&log, Some(&plugin)))
        }
        None => (
            engine_registry(root, replay_grants(&log)).map_err(|err| err.to_string())?,
            replay_open(&log, None),
        ),
    };
    let report = replay_calls(&mut registry, &log, &open)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&report).unwrap_or_default()
    );
    if report["same_hash"] == true && report["same_ticks"] == true {
        Ok(())
    } else {
        Err("the replay did not end where the log did".into())
    }
}

/// How calls are authorised: by the server's grants alone, or under a capability token.
struct TokenArgs {
    task: Option<String>,
    grant: Option<String>,
    key: Option<String>,
    token: Option<String>,
}

/// How each served registry is made: the same audit sealer and the same count of token quota
/// use for the whole run, and the token mode the arguments ask for.
struct Maker {
    root: PathBuf,
    grants: Grants,
    sealer: Arc<DevIssuer>,
    /// What each token has used, shared by every registry this run makes, so a token's quotas
    /// are one count however many HTTP sessions use it (MCP-27).
    ledger: TokenLedger,
    mode: TokenMode,
    /// Process sessions' config, made once, so every registry shares its child budget and the
    /// server runs at most `MAX_CHILDREN` session children however many HTTP sessions it has
    /// (MCP-30).
    processes: Option<euc_engine_mcp::ProcessConfig>,
}

enum TokenMode {
    /// The server's grants alone.
    Open,
    /// A key made for this run, and the one token it issued for the task: every registry runs
    /// under that token.
    Task {
        verifier: TokenVerifier,
        token: String,
    },
    /// Tokens from the issuer with this key, given with `--token` or sent by the client.
    Key {
        verifier: TokenVerifier,
        token: Option<String>,
    },
}

impl Maker {
    fn new(root: &Path, grants: Grants, auth: &TokenArgs) -> Result<Self, String> {
        // Seals the audit segments this run closes, with a key that lives only as long as the run.
        let sealer = DevIssuer::generate()?;
        let key: String = sealer
            .verifier()
            .key()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        eprintln!("eucalyptus-mcp: audit segments sealed with key {key}");
        let mode = match (&auth.task, &auth.key) {
            (None, None) => {
                if auth.token.is_some() || auth.grant.is_some() {
                    return Err("--token needs --token-key, and --grant needs --task".into());
                }
                TokenMode::Open
            }
            (Some(_), Some(_)) => return Err("use --task or --token-key, not both".into()),
            (Some(task), None) => {
                let scopes = match &auth.grant {
                    Some(list) => parse_scopes(list)?,
                    None => grants.clone(),
                };
                // One token for the task, however many registries the run makes.
                let issuer = DevIssuer::generate()?;
                let settings = TokenSettings::load(root);
                let (token, claims) = issuer.issue(task, "eucalyptus-mcp", scopes, settings)?;
                let scopes: Vec<&str> = claims.scopes.iter().map(Permission::as_str).collect();
                eprintln!(
                    "eucalyptus-mcp: token {} for task {task}: {}; expires in {} s",
                    claims.id_hex(),
                    scopes.join(", "),
                    settings.ttl_s
                );
                TokenMode::Task {
                    verifier: issuer.verifier(),
                    token,
                }
            }
            (None, Some(key)) => TokenMode::Key {
                verifier: TokenVerifier::from_hex(key)
                    .ok_or("--token-key needs a 64-digit hex ed25519 public key")?,
                token: auth.token.clone(),
            },
        };
        Ok(Self {
            root: root.to_path_buf(),
            grants,
            sealer: Arc::new(sealer),
            ledger: TokenLedger::new(),
            mode,
            processes: euc_engine_mcp::ProcessConfig::for_server(root),
        })
    }

    /// Who presents a token when the registries are served over HTTP. Only a server that
    /// checks tokens and holds none itself has each client present its own; in every other
    /// mode no client presents anything, so the server must stay on loopback.
    fn http_auth(&self) -> HttpAuth {
        match &self.mode {
            TokenMode::Key {
                verifier,
                token: None,
            } => HttpAuth::ClientToken(verifier.clone()),
            TokenMode::Open | TokenMode::Task { .. } | TokenMode::Key { .. } => HttpAuth::Local,
        }
    }

    /// A served registry, with a token verifier and token when the arguments ask for one.
    fn make(&self) -> Result<Registry, String> {
        let mut registry =
            serve_registry_with(&self.root, self.grants.clone(), self.processes.clone())
                .map_err(|err| err.to_string())?;
        if let Some(audit) = registry.audit().cloned() {
            registry = registry.with_audit(audit.with_signer(self.sealer.clone()));
        }
        match &self.mode {
            TokenMode::Open => Ok(registry),
            TokenMode::Task { verifier, token } => {
                let mut registry = registry
                    .with_token_verifier(verifier.clone())
                    .with_token_ledger(self.ledger.clone());
                registry
                    .present_token(token)
                    .map_err(|err| err.to_string())?;
                Ok(registry)
            }
            TokenMode::Key { verifier, token } => {
                let mut registry = registry
                    .with_token_verifier(verifier.clone())
                    .with_token_ledger(self.ledger.clone());
                if let Some(token) = token {
                    registry
                        .present_token(token)
                        .map_err(|err| err.to_string())?;
                }
                Ok(registry)
            }
        }
    }
}

fn registry(root: &Path, grants: Grants, auth: &TokenArgs) -> Result<Registry, String> {
    Maker::new(root, grants, auth)?.make()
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

/// Lists only `profile`'s tools from `registry`, when one is named (MCP-12).
fn with_profile(mut registry: Registry, profile: Option<&str>) -> Result<Registry, String> {
    registry
        .use_profile(profile)
        .map_err(|err| err.to_string())?;
    Ok(registry)
}

fn serve(
    root: &Path,
    grants: Grants,
    auth: &TokenArgs,
    http: Option<Option<String>>,
    profile: Option<String>,
) -> Result<(), String> {
    if let Some(bind) = http {
        let bind = bind.or_else(|| http_bind(root)).ok_or(
            "--http needs an address: pass --http 127.0.0.1:PORT or set mcp.http_bind in config/engine-mcp.ron",
        )?;
        let maker = Maker::new(root, grants, auth)?;
        // A bad --profile is refused before the server binds.
        if let Some(id) = profile.as_deref() {
            let (known, _) = euc_engine_mcp::profiles::load_profiles(root);
            if !known.iter().any(|p| p.id == id) {
                let ids: Vec<&str> = known.iter().map(|p| p.id.as_str()).collect();
                return Err(format!(
                    "no tool profile `{id}`; profiles: {}",
                    ids.join(", ")
                ));
            }
        }
        let mut server = HttpServer::bind(&bind, maker.http_auth(), move || {
            with_profile(maker.make()?, profile.as_deref())
        })?
        .with_session_idle_s(http_session_idle_s(root));
        let addr = server.local_addr().map_err(|err| err.to_string())?;
        eprintln!(
            "eucalyptus-mcp: serving {} over HTTP at http://{addr}{HTTP_PATH}",
            root.display()
        );
        return server.serve().map_err(|err| format!("http: {err}"));
    }
    let read_only = !grants.allows(Permission::EditorDrive);
    let registry = with_profile(registry(root, grants, auth)?, profile.as_deref())?;
    eprintln!(
        "eucalyptus-mcp: serving {} with {} tools over stdio",
        root.display(),
        registry.listed_tools().len()
    );
    let mut watch = StudioWatch::new(root, read_only);
    // Tasks are live resources a client may subscribe to (MCP-12); stdio can tell it when one
    // changes.
    McpServer::new(registry)
        .with_live_resources(root)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    use euc_agent_surface::Quotas;
    use euc_engine_mcp::check_bind;

    fn maker(task: Option<&str>, key: Option<&str>, token: Option<&str>) -> Maker {
        // A folder with no project: nothing is read from it or written to it.
        let root = std::env::temp_dir().join(format!("euc_mcp_maker_{}", std::process::id()));
        maker_at(&root, task, key, token)
    }

    fn maker_at(root: &Path, task: Option<&str>, key: Option<&str>, token: Option<&str>) -> Maker {
        let auth = TokenArgs {
            task: task.map(str::to_string),
            grant: None,
            key: key.map(str::to_string),
            token: token.map(str::to_string),
        };
        Maker::new(root, Grants::all(), &auth).unwrap()
    }

    fn hex(key: [u8; 32]) -> String {
        key.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The time the quota test's registries read: fixed, so no minute ends during the test.
    static QUOTA_NOW_MS: AtomicU64 = AtomicU64::new(0);

    fn quota_now() -> u64 {
        QUOTA_NOW_MS.load(Ordering::SeqCst)
    }

    /// Calls `engine_status` in each registry in turn until one is refused for the minute's
    /// quota, and returns how many calls were let through.
    fn calls_before_the_quota(registries: &mut [Registry]) -> usize {
        for n in 0..1000 {
            let registry = &mut registries[n % registries.len()];
            let result = registry.call(
                "engine_status",
                &serde_json::json!({}),
                &CallContext::new("t"),
            );
            if let Err(error) = result
                && error.code() == "quota_exceeded"
            {
                assert!(
                    error.to_string().contains("mcp.quota_calls_per_min"),
                    "{error}"
                );
                return n;
            }
        }
        panic!("no call was refused");
    }

    /// MCP-27: every registry a run makes counts against one ledger, so a client cannot get a
    /// token's quota again by opening another session.
    #[test]
    fn a_runs_registries_share_one_ledger() {
        #[allow(clippy::disallowed_methods)]
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        // A little after now, so the tokens issued below are already valid at that time.
        QUOTA_NOW_MS.store(now_ms + 2000, Ordering::SeqCst);

        // --token-key: two clients' registries, each given the same token of one call a minute.
        let issuer = DevIssuer::generate().unwrap();
        let settings = TokenSettings {
            quotas: Quotas {
                calls_per_min: 1,
                ..Quotas::default()
            },
            ..TokenSettings::default()
        };
        let (token, _) = issuer
            .issue("MCP-27", "test", Grants::all(), settings)
            .unwrap();
        let clients = maker(None, Some(&hex(issuer.verifier().key())), None);
        let mut registries: Vec<Registry> = (0..2)
            .map(|_| {
                let mut registry = clients.make().unwrap().with_clock(quota_now);
                registry.present_token(&token).unwrap();
                registry
            })
            .collect();
        assert_eq!(calls_before_the_quota(&mut registries), 1);

        // --task: the run's own token, with the least quota the setting allows (10 a minute).
        let root = std::env::temp_dir().join(format!("euc_mcp_maker_quota_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(
            root.join("config/engine-mcp.ron"),
            r#"{"mcp.quota_calls_per_min": 10}"#,
        )
        .unwrap();
        let task = maker_at(&root, Some("MCP-27"), None, None);
        let mut registries: Vec<Registry> = (0..2)
            .map(|_| task.make().unwrap().with_clock(quota_now))
            .collect();
        assert_eq!(calls_before_the_quota(&mut registries), 10);
        fs::remove_dir_all(&root).unwrap();
    }

    /// M1: only `--token-key` with no `--token` has each client present its own token, so only
    /// it may bind an address that is not loopback. The allowed case is checked here and not by
    /// starting the binary, so no test listens on every interface.
    #[test]
    fn only_client_tokens_may_bind_beyond_loopback() {
        let issuer = DevIssuer::generate().unwrap();
        let key: String = issuer
            .verifier()
            .key()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let (token, _) = issuer
            .issue("MCP-04", "test", Grants::all(), TokenSettings::default())
            .unwrap();
        let local = [
            ("no flags", maker(None, None, None)),
            ("--task", maker(Some("MCP-04"), None, None)),
            (
                "--token-key with --token",
                maker(None, Some(&key), Some(&token)),
            ),
        ];
        for (mode, maker) in &local {
            let auth = maker.http_auth();
            assert!(matches!(auth, HttpAuth::Local), "{mode}");
            for open in ["0.0.0.0:0", "[::]:0"] {
                let refused = check_bind(open, &auth).unwrap_err();
                assert!(refused.contains("token of its own"), "{mode}: {refused}");
            }
            assert!(check_bind("127.0.0.1:0", &auth).is_ok(), "{mode}");
        }
        let clients = maker(None, Some(&key), None);
        let auth = clients.http_auth();
        assert!(
            matches!(&auth, HttpAuth::ClientToken(verifier) if verifier.key() == issuer.verifier().key())
        );
        for bind in ["0.0.0.0:0", "[::]:0", "127.0.0.1:0"] {
            assert!(check_bind(bind, &auth).is_ok(), "{bind}");
        }
        // That server's registries check tokens and hold none: nothing is presented for a client.
        let registry = clients.make().unwrap();
        assert!(registry.needs_token() && registry.token().is_none());
    }

    /// MCP-27: `--task` issues its token once, and every registry of the run runs under it.
    #[test]
    fn a_task_run_has_one_token() {
        let maker = maker(Some("MCP-27"), None, None);
        let first = maker.make().unwrap().token().unwrap().token_id;
        let second = maker.make().unwrap().token().unwrap().token_id;
        assert_eq!(first, second);
    }
}
