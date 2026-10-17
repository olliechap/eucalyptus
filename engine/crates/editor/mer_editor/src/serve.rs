//! Serving this studio to agents: its `editor_*` tools, through the project's mailbox.
//!
//! While the person has `editor.agent.serve` on (Agents > Let agents drive this studio),
//! [`poll`] keeps a [`StudioHost`] running for the project. Agents' harnesses reach it through
//! `eucalyptus-mcp`, which lists the studio's tools beside the engine's and passes each call
//! through files in `.eucalyptus/studio/` (see `mer_engine_mcp::studio`). Each frame runs the
//! calls waiting, within `mcp.sync_budget_us`, through the same [`EditorTools`] and
//! [`StudioStore`] the person's own edits use. An agent's changes are its own, staged for the
//! person to accept or reject in History. Every command a plugin or page registers is served,
//! play-in-editor's among them, and the list is published again when it changes.
//!
//! The studio opens no port and calls no model. The server writes the audit log.

use std::collections::{BTreeSet, VecDeque};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use egui::{Align, Layout, Ui};
use mer_agent_surface::{validate, Args, ToolError, ToolOutput};
use mer_agents::{ContentAgent, ContentScene, TaskKind, CONTENT_AGENTS};
use mer_editor_core::{DocumentId, EditorTools, SelectionItem};
use mer_engine_mcp::studio::{ClientInfo, HostInfo, LinkSettings, StudioCall};
use mer_engine_mcp::StudioHost;
use serde_json::json;

use crate::editing::{settings_document, StudioStore};
use crate::icons::Icon;
use crate::shell::harness_name;
use crate::studio::{Command, Studio};
use crate::theme::size;
use crate::widgets::{self, Tone};

/// The person's invitation: serve this studio's tools to agents. editor-shell declares it.
pub const SERVE_SETTING: &str = "editor.agent.serve";

/// Where the studio logs agents' calls; the Output panel shows them.
const LOG: &str = "mer.editor.agents";

/// Calls kept for the Agents page.
const RECENT: usize = 40;

/// How long to wait before trying again when serving did not start.
const RETRY: Duration = Duration::from_secs(2);

/// How often `host.json` hears what the person has open.
const DESCRIBE: Duration = Duration::from_millis(500);

/// One call an agent made, for the Agents page.
#[derive(Clone, Debug, PartialEq)]
pub struct Served {
    pub at_ms: u64,
    pub client: String,
    pub tool: String,
    /// Its result: whether it staged a change, or why it failed.
    pub outcome: Result<bool, String>,
    pub duration_us: u64,
    /// Slower than `mcp.sync_call_warn_us`.
    pub slow: bool,
}

/// Serving's state, kept on the studio.
pub struct State {
    host: Option<StudioHost>,
    tools: Option<EditorTools>,
    /// How many commands the published tools came from.
    commands: usize,
    settings: LinkSettings,
    /// Why serving did not start, while the setting is on.
    pub problem: Option<String>,
    retry_at: Option<Instant>,
    described: Option<Instant>,
    /// The newest calls first.
    pub recent: VecDeque<Served>,
    /// Calls run since serving started.
    pub calls: u64,
    /// Runs the person was told about, by client and run.
    told: BTreeSet<(String, String)>,
    /// Off in unit tests unless a test turns it on, so drawing pages never serves the
    /// repository.
    pub allow: bool,
    /// What the person typed for each content agent.
    pub asks: [String; CONTENT_AGENTS.len()],
}

impl Default for State {
    fn default() -> Self {
        Self {
            host: None,
            tools: None,
            commands: 0,
            settings: LinkSettings::default(),
            problem: None,
            retry_at: None,
            described: None,
            recent: VecDeque::new(),
            calls: 0,
            told: BTreeSet::new(),
            allow: !cfg!(test),
            asks: Default::default(),
        }
    }
}

impl State {
    pub fn serving(&self) -> bool {
        self.host.is_some()
    }

    /// The servers connected now, newest first.
    pub fn clients(&self) -> Vec<ClientInfo> {
        self.host
            .as_ref()
            .map(StudioHost::clients)
            .unwrap_or_default()
    }

    /// How many tools agents get.
    pub fn tool_count(&self) -> usize {
        self.tools.as_ref().map_or(0, |tools| tools.tools().len())
    }

    /// Why the mailbox could not be written lately.
    pub fn error(&self) -> Option<String> {
        self.host.as_ref().and_then(StudioHost::error)
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or(0)
}

/// One frame of serving: start or stop with the setting, publish new commands, say what is
/// open, and run the calls waiting.
pub fn poll(studio: &mut Studio, ctx: &egui::Context) {
    if !(studio.serve.allow && studio.settings.serve_agents) {
        stop(studio);
        return;
    }
    if studio.serve.host.is_none() && !start(studio, ctx) {
        return;
    }
    republish(studio);
    describe(studio, false);
    run_calls(studio, Some(ctx));
}

fn stop(studio: &mut Studio) {
    studio.serve.problem = None;
    studio.serve.retry_at = None;
    studio.serve.tools = None;
    if studio.serve.host.take().is_some() {
        tracing::info!(target: LOG, "Stopped serving the studio to agents");
    }
}

fn start(studio: &mut Studio, ctx: &egui::Context) -> bool {
    if studio.serve.retry_at.is_some_and(|at| Instant::now() < at) {
        return false;
    }
    let root = studio.root().clone();
    let tools = EditorTools::new(&studio.editing.core);
    let wake = {
        let ctx = ctx.clone();
        move || ctx.request_repaint()
    };
    match StudioHost::start(&root, host_info(studio), tools.tools(), wake) {
        Ok(host) => {
            tracing::info!(target: LOG, tools = tools.tools().len(), "Serving the studio to agents");
            let serve = &mut studio.serve;
            serve.settings = LinkSettings::load(&root);
            serve.commands = studio.editing.core.dispatcher.list().count();
            serve.tools = Some(tools);
            serve.host = Some(host);
            serve.problem = None;
            serve.retry_at = None;
            serve.described = Some(Instant::now());
            serve.calls = 0;
            true
        }
        Err(why) => {
            if studio.serve.problem.as_deref() != Some(why.as_str()) {
                tracing::warn!(target: LOG, %why, "The studio is not serving agents");
            }
            studio.serve.problem = Some(why);
            studio.serve.retry_at = Some(Instant::now() + RETRY);
            ctx.request_repaint_after(RETRY);
            false
        }
    }
}

/// Publishes the tools again after commands were registered or removed, such as a plugin's.
fn republish(studio: &mut Studio) {
    let count = studio.editing.core.dispatcher.list().count();
    if count == studio.serve.commands {
        return;
    }
    let tools = EditorTools::new(&studio.editing.core);
    if let Some(host) = &studio.serve.host {
        host.publish(tools.tools());
    }
    tracing::info!(target: LOG, tools = tools.tools().len(), "Agents get the studio's new commands");
    studio.serve.commands = count;
    studio.serve.tools = Some(tools);
}

/// The level open in World, as agents see it: `sample/main`.
fn level_name(studio: &Studio) -> Option<String> {
    let level = studio.world.level.as_ref()?;
    Some(match &level.doc.path {
        Some(path) => format!("{}/{}", path.world, path.level),
        None => "new level".into(),
    })
}

/// The document an agent's call changes when it names none: the open level, else settings.
fn agent_focus(studio: &Studio) -> DocumentId {
    studio
        .world
        .level
        .as_ref()
        .map_or_else(settings_document, |level| level.id.clone())
}

fn selected_entities(studio: &Studio) -> Vec<u64> {
    studio
        .editing
        .core
        .selection()
        .items()
        .iter()
        .filter_map(|item| match item {
            SelectionItem::Entity { entity } => Some(*entity),
            _ => None,
        })
        .collect()
}

fn host_info(studio: &Studio) -> HostInfo {
    HostInfo {
        person: studio.person().to_string(),
        page: studio.page.label().to_string(),
        level: level_name(studio),
        document: agent_focus(studio).as_str().to_string(),
        selected: studio.editing.core.selection().len(),
        staged: studio.editing.core.transactions.staged_groups().len(),
        ..HostInfo::default()
    }
}

/// Tells `host.json` what the person has open, at most every [`DESCRIBE`] unless `now`.
fn describe(studio: &mut Studio, now: bool) {
    if !now
        && studio
            .serve
            .described
            .is_some_and(|at| at.elapsed() < DESCRIBE)
    {
        return;
    }
    studio.serve.described = Some(Instant::now());
    let info = host_info(studio);
    if let Some(host) = &studio.serve.host {
        host.update(|shared| {
            shared.person = info.person;
            shared.page = info.page;
            shared.level = info.level;
            shared.document = info.document;
            shared.selected = info.selected;
            shared.staged = info.staged;
        });
    }
}

/// Runs the calls waiting, oldest first, within `mcp.sync_budget_us`. At least one runs each
/// frame; the rest wait for the next.
fn run_calls(studio: &mut Studio, ctx: Option<&egui::Context>) {
    let (Some(host), Some(tools)) = (studio.serve.host.take(), studio.serve.tools.take()) else {
        return;
    };
    let budget = Duration::from_micros(studio.serve.settings.sync_budget_us);
    let warn = Duration::from_micros(studio.serve.settings.sync_call_warn_us);
    let started = Instant::now();
    let mut ran = 0;
    while ran == 0 || started.elapsed() < budget {
        let Some(call) = host.next_call() else {
            break;
        };
        let begun = Instant::now();
        let result = run_call(studio, ctx, &tools, &call);
        let took = begun.elapsed();
        host.reply(&call, &result, took);
        note(studio, &call, &result, took, took > warn);
        ran += 1;
    }
    studio.serve.host = Some(host);
    studio.serve.tools = Some(tools);
    if ran > 0 {
        describe(studio, true);
        // Draw the change, and run what is left on the next frame.
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    }
}

/// Runs one call as its agent. The server checked the grants and the arguments; the studio
/// checks both again against its own tools.
fn run_call(
    studio: &mut Studio,
    ctx: Option<&egui::Context>,
    tools: &EditorTools,
    call: &StudioCall,
) -> Result<ToolOutput, ToolError> {
    let tool = tools
        .tool(&call.tool)
        .ok_or_else(|| ToolError::UnknownTool {
            name: call.tool.clone(),
            hint: "The studio's commands changed: list the tools again.".into(),
        })?;
    if !call.grants.allows(tool.permission) {
        return Err(ToolError::PermissionDenied {
            tool: call.tool.clone(),
            permission: tool.permission,
        });
    }
    validate(&tool.input, &call.args)?;
    let focus = agent_focus(studio);
    let mut store = StudioStore {
        settings: &mut studio.settings,
        project: &mut studio.project,
        graphs: &mut studio.graphs.docs,
        prefs_changed: false,
        level: studio.world.level.as_mut().map(|level| &mut level.doc),
    };
    let (result, requests) = tools.call_for_host(
        &mut studio.editing.core,
        &mut store,
        focus,
        &call.grants,
        &call.tool,
        Args(&call.args),
        &call.context(),
    );
    if store.prefs_changed {
        studio.settings_changed(ctx);
    }
    // As for the person's commands: `pie.start` saves the open level first, and so on.
    studio.host_requests(&requests);
    result
}

/// Logs a call, keeps it for the Agents page, and tells the person when an agent's run first
/// stages a change.
fn note(
    studio: &mut Studio,
    call: &StudioCall,
    result: &Result<ToolOutput, ToolError>,
    took: Duration,
    slow: bool,
) {
    let ctx = call.context();
    let us = took.as_micros() as u64;
    let outcome = match result {
        Ok(output) => {
            tracing::info!(target: LOG, client = %ctx.client, tool = %call.tool, us, "An agent called the studio");
            Ok(output.value.get("staged") == Some(&json!(true)))
        }
        Err(error) => {
            tracing::warn!(target: LOG, client = %ctx.client, tool = %call.tool, us, %error, "An agent's call failed");
            Err(error.to_string())
        }
    };
    if slow {
        tracing::warn!(target: LOG, tool = %call.tool, us, "An agent's call was slow");
    }
    if outcome == Ok(true) {
        let run = call
            .args
            .get("run")
            .and_then(|run| run.as_str())
            .map(str::to_string)
            .or(ctx.run.clone())
            .unwrap_or_default();
        if studio.serve.told.insert((ctx.client.clone(), run)) {
            studio.toast(format!(
                "{} staged a change in the studio. Accept or reject it in History.",
                harness_name(&ctx.client)
            ));
        }
    }
    studio.serve.calls += 1;
    studio.serve.recent.push_front(Served {
        at_ms: now_ms(),
        client: ctx.client,
        tool: call.tool.clone(),
        outcome,
        duration_us: us,
        slow,
    });
    studio.serve.recent.truncate(RECENT);
}

/// Where the person is, for a content agent's task.
pub fn scene(studio: &Studio) -> ContentScene {
    let selected = studio
        .world
        .level
        .as_ref()
        .map(|level| {
            selected_entities(studio)
                .into_iter()
                .filter_map(|guid| level.doc.actor(guid))
                .take(12)
                .map(|actor| {
                    format!(
                        "{} ({})",
                        actor.name,
                        mer_editor_world::guid_text(actor.guid)
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    ContentScene {
        level: level_name(studio),
        selected,
    }
}

/// Files a content agent's task as the person, with what is open and selected.
pub fn file_content_task(
    studio: &mut Studio,
    agent: &ContentAgent,
    ask: &str,
) -> Result<u64, String> {
    let scene = scene(studio);
    studio.project.create_task_with(
        &agent.title(ask),
        &agent.intent(ask, &scene),
        TaskKind::Content,
        agent.meta(&scene),
    )
}

fn set_serving(studio: &mut Studio, on: bool) {
    studio.run(Command::Edit(
        "settings.set".into(),
        json!({"key": SERVE_SETTING, "value": on}),
    ));
}

/// The Agents page's part: the switch, who is connected, what they called, and the content
/// agents.
pub fn panel(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    ui.add_space(20.0);
    widgets::section(ui, "LET AGENTS DRIVE THIS STUDIO");
    ui.add_space(6.0);
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                widgets::strong(ui, "Let agents drive this studio", size::BODY);
                widgets::text(
                    ui,
                    "Connected agents get this studio's editor tools: they read the open level and stage changes you accept or reject in History. The link is files in .eucalyptus/studio/; nothing opens a port.",
                    size::SMALL,
                    p.text3,
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut on = studio.settings.serve_agents;
                if widgets::switch(ui, &mut on)
                    .on_hover_text("Let agents drive this studio (editor.agent.serve)")
                    .changed()
                {
                    set_serving(studio, on);
                }
            });
        });
        ui.add_space(8.0);
        let serve = &studio.serve;
        let (label, color, line) = if serve.serving() {
            let clients = serve.clients().len();
            (
                "Serving",
                p.running,
                format!(
                    "{} tools to agents. {} connected; {} calls since it started.",
                    serve.tool_count(),
                    match clients {
                        0 => "No agent is".to_string(),
                        1 => "1 agent is".to_string(),
                        n => format!("{n} agents are"),
                    },
                    serve.calls
                ),
            )
        } else if let Some(problem) = &serve.problem {
            ("Not serving", p.danger, problem.clone())
        } else if !serve.allow {
            ("Off", p.text3, "Tests do not serve.".to_string())
        } else {
            (
                "Off",
                p.text3,
                "Agents get the engine's tools only. Turn this on while you work with an agent in the studio.".to_string(),
            )
        };
        ui.horizontal_wrapped(|ui| {
            widgets::pill(ui, label, color);
            widgets::text(ui, &line, size::SMALL, p.text2);
        });
        if let Some(error) = serve.error() {
            widgets::text(
                ui,
                &format!("The link's files could not be written: {error}"),
                size::SMALL,
                p.danger,
            );
        }
        if !serve.serving() {
            return;
        }
        if studio.world.level.is_none() {
            widgets::text(
                ui,
                "No level is open: agents can read and change one once you open it in World.",
                size::SMALL,
                p.text3,
            );
        }
        let clients = serve.clients();
        if !clients.is_empty() {
            ui.add_space(6.0);
            for client in &clients {
                let mut parts = vec![harness_name(&client.client)];
                parts.push(format!("since {}", widgets::ago(client.started_ms)));
                if client.read_only {
                    parts.push("read-only: no editor tools".into());
                }
                let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
                widgets::meta(ui, &parts, p.text2);
            }
        }
        let recent: Vec<Served> = serve.recent.iter().take(8).cloned().collect();
        if !recent.is_empty() {
            ui.add_space(8.0);
            widgets::text(ui, "Recent calls", size::SMALL, p.text3);
            for served in &recent {
                ui.horizontal(|ui| {
                    let (word, tone) = match &served.outcome {
                        Ok(true) => ("staged", p.review),
                        Ok(false) => ("ok", p.added),
                        Err(_) => ("failed", p.danger),
                    };
                    widgets::pill(ui, word, tone);
                    let mut line = format!(
                        "{} · {} · {} · {:.1} ms",
                        widgets::ago(served.at_ms),
                        harness_name(&served.client),
                        served.tool,
                        served.duration_us as f64 / 1000.0
                    );
                    if served.slow {
                        line.push_str(" · slow");
                    }
                    let response = widgets::text(ui, &line, size::SMALL, p.text2);
                    if let Err(error) = &served.outcome {
                        response.on_hover_text(error);
                    }
                });
            }
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if widgets::button(ui, Tone::Secondary, Some(Icon::Stop), "Stop serving")
                .on_hover_text("Agents lose the studio's tools at once; calls waiting are refused. Staged changes stay for you to review.")
                .clicked()
            {
                set_serving(studio, false);
            }
            if widgets::button(ui, Tone::Ghost, Some(Icon::Review), "Open History")
                .on_hover_text("Accept or reject agents' staged changes")
                .clicked()
            {
                studio.run(Command::ShowHistory);
            }
        });
    });
    ui.add_space(20.0);
    content_agents(ui, studio);
}

/// Placement, dressing and lighting: file a task for an agent to make a staged suggestion.
fn content_agents(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    widgets::section(ui, "CONTENT AGENTS");
    ui.add_space(4.0);
    let note = if !studio.serve.serving() {
        "Each files a task an agent works on in this studio. Turn on Let agents drive this studio first, so it can reach the open level."
    } else if studio.world.level.is_none() {
        "Each files a task an agent works on in this studio. Open a level in World first."
    } else {
        "Each files a task an agent works on in this studio: it places things as a staged suggestion, and you accept or reject it in History."
    };
    widgets::paragraph(ui, note, p.text3);
    ui.add_space(6.0);
    let harness = studio
        .project
        .harnesses
        .iter()
        .find(|status| status.ready_to_launch())
        .map(|status| status.harness);
    let columns = if ui.available_width() > 900.0 { 3 } else { 1 };
    for chunk in CONTENT_AGENTS.chunks(columns) {
        ui.columns(columns, |cols| {
            for (col, agent) in cols.iter_mut().zip(chunk) {
                let index = CONTENT_AGENTS
                    .iter()
                    .position(|known| known.id == agent.id)
                    .unwrap_or(0);
                widgets::card(col, |ui| {
                    ui.set_width(ui.available_width());
                    widgets::strong(ui, agent.name, size::HEADING);
                    widgets::text(ui, agent.summary, size::SMALL, p.text2);
                    ui.add_space(6.0);
                    let mut ask = std::mem::take(&mut studio.serve.asks[index]);
                    widgets::text_box(ui, &mut ask, agent.ask_hint, 2);
                    ui.add_space(6.0);
                    let mut file = false;
                    let mut run = None;
                    ui.horizontal_wrapped(|ui| {
                        if widgets::button(ui, Tone::Secondary, Some(Icon::Plus), "File task")
                            .on_hover_text(format!(
                                "Files \"{}\" for an agent, with the open level and your selection",
                                agent.action
                            ))
                            .clicked()
                        {
                            file = true;
                        }
                        if let Some(harness) = harness {
                            if widgets::button(
                                ui,
                                Tone::Ghost,
                                Some(Icon::Play),
                                &format!("File and run in {}", harness.name),
                            )
                            .on_hover_text(
                                "Files the task, then opens a terminal with the agent on it",
                            )
                            .clicked()
                            {
                                file = true;
                                run = Some(harness);
                            }
                        }
                    });
                    if file {
                        match file_content_task(studio, agent, &ask) {
                            Ok(id) => {
                                ask.clear();
                                studio.toast(format!("Filed task #{id}"));
                                match run {
                                    Some(harness) => studio.run(Command::Launch(harness, Some(id))),
                                    None => studio.run(Command::OpenTask(id)),
                                }
                            }
                            Err(error) => {
                                studio.toast_failure(format!("The task was not filed. {error}"))
                            }
                        }
                    }
                    studio.serve.asks[index] = ask;
                });
            }
        });
        ui.add_space(8.0);
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use mer_agent_surface::Grants;
    use mer_editor_core::ParticipantKind;
    use mer_engine_mcp::{serve_registry, McpServer};
    use serde_json::Value;

    use super::*;
    use crate::studio::Page;

    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                copy_dir(&path, &to.join(entry.file_name()));
            } else {
                std::fs::copy(&path, to.join(entry.file_name())).unwrap();
            }
        }
    }

    /// A project of its own with the sample level, so nothing is written to the repository.
    fn project(name: &str) -> PathBuf {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let root = std::env::temp_dir().join(format!("mer_serve_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        copy_dir(
            &repo.join("engine/content/world/sample"),
            &root.join("engine/content/world/sample"),
        );
        std::fs::create_dir_all(root.join("engine/content/meshes")).unwrap();
        std::fs::copy(
            repo.join("engine/content/meshes/box.gltf"),
            root.join("engine/content/meshes/box.gltf"),
        )
        .unwrap();
        root
    }

    fn frame(ctx: &egui::Context, studio: &mut Studio) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| studio.show(ui))
            .textures_delta
            .clear();
    }

    /// A harness's MCP session, scripted: no model, the same requests a model would make.
    struct Harness {
        server: McpServer,
        next: u64,
    }

    impl Harness {
        fn connect(root: &Path, grants: Grants) -> Self {
            let mut harness = Self {
                server: McpServer::new(serve_registry(root, grants).unwrap()),
                next: 0,
            };
            harness.request(
                "initialize",
                json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "claude-code", "version": "1"}}),
            );
            harness
        }

        fn request(&mut self, method: &str, params: Value) -> Value {
            self.next += 1;
            let line =
                json!({"jsonrpc": "2.0", "id": self.next, "method": method, "params": params});
            let reply: Value =
                serde_json::from_str(&self.server.handle_line(&line.to_string()).unwrap()).unwrap();
            assert!(reply.get("error").is_none(), "{method}: {reply}");
            reply["result"].clone()
        }

        fn tools(&mut self) -> Vec<String> {
            self.request("tools/list", json!({}))["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tool| tool["name"].as_str().unwrap().to_string())
                .collect()
        }

        /// Calls a tool and returns its structured result, failing the test on a tool error.
        fn call(&mut self, tool: &str, args: Value) -> Value {
            let result = self.request("tools/call", json!({"name": tool, "arguments": args}));
            assert_eq!(result["isError"], false, "{tool}: {result}");
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
        }
    }

    /// Runs studio frames until `work` is done on another thread, as the studio's event loop
    /// would while the harness waits on the mailbox.
    fn with_frames<T: Send + 'static>(
        ctx: &egui::Context,
        studio: &mut Studio,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> T {
        let thread = std::thread::spawn(work);
        let until = Instant::now() + Duration::from_secs(120);
        while !thread.is_finished() {
            assert!(Instant::now() < until, "the harness never finished");
            frame(ctx, studio);
            std::thread::sleep(Duration::from_millis(5));
        }
        thread.join().unwrap()
    }

    #[test]
    fn a_scripted_agent_places_a_staged_suggestion_through_the_served_studio() {
        let root = project("placement");
        let ctx = egui::Context::default();
        let mut studio = Studio::new(&ctx, &root);
        studio.page = Page::Agents;
        studio.serve.allow = true;
        // The person lets agents drive the studio and opens the sample level.
        studio.settings.serve_agents = true;
        let level = mer_editor_world::find_levels(&root)
            .into_iter()
            .find(|level| level.world == "sample" && level.level == "main")
            .expect("the sample level");
        crate::pages::world::open_level(&mut studio, level);
        frame(&ctx, &mut studio);
        assert!(studio.serve.serving(), "{:?}", studio.serve.problem);
        let before = studio.world.level.as_ref().unwrap().doc.actors().count();

        // They ask for a placement suggestion from the Agents page's template.
        let agent = ContentAgent::find("placement").unwrap();
        let task = file_content_task(&mut studio, agent, "Two crates beside the lamp").unwrap();
        let intent = studio.project.task(task).unwrap().intent.clone();
        assert!(intent.contains("sample/main") && intent.contains("world_editor.place"));

        // The agent works the task through eucalyptus-mcp, as its brief says.
        let at = root.clone();
        let (placed, group) = with_frames(&ctx, &mut studio, move || {
            let mut harness = Harness::connect(&at, Grants::all());
            let tools = harness.tools();
            for tool in [
                "editor_status",
                "editor_invoke",
                "editor_stage_list",
                "editor_cmd_world_editor_find",
                "editor_cmd_world_editor_place",
                "tasks_update",
            ] {
                assert!(tools.contains(&tool.to_string()), "{tool} is served");
            }
            let read = harness.call("tasks_get", json!({"id": task}));
            assert!(read["intent"].as_str().unwrap().contains("editor_status"));
            harness.call("tasks_update", json!({"id": task, "state": "in_progress"}));
            let status = harness.call("editor_status", json!({}));
            assert_eq!(status["studio"], "serving");
            assert_eq!(status["level"], "sample/main");
            let lamp = harness.call(
                "editor_cmd_world_editor_find",
                json!({"query": "name:Lamp", "components": true}),
            );
            let lamp = &lamp["result"]["actors"][0];
            assert!(lamp["components"]["Light"].is_object(), "{lamp}");
            let at: Vec<f64> = lamp["position"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap())
                .collect();
            let run = format!("task-{task}");
            let placed = harness.call(
                "editor_invoke",
                json!({"id": "world_editor.place", "run": run, "args": {
                    "asset": "box",
                    "transforms": [
                        {"position": [at[0] + 1.5, at[1] + 2.0, at[2]], "rotation": [0, 15, 0]},
                        {"position": [at[0] - 1.5, at[1] + 2.0, at[2]], "rotation": [0, -20, 0]}
                    ],
                    "mode": "surface"
                }}),
            );
            assert_eq!(placed["staged"], true, "{placed}");
            let placed: Vec<String> = placed["result"]["entities"]
                .as_array()
                .unwrap()
                .iter()
                .map(|guid| guid.as_str().unwrap().to_string())
                .collect();
            let checked = harness.call("editor_cmd_world_editor_validate", json!({}));
            assert!(checked["result"].is_object() || checked["result"].is_array());
            let staged = harness.call("editor_stage_list", json!({}));
            let staged = staged.as_array().unwrap();
            assert_eq!(staged.len(), 1, "one run is one group: {staged:?}");
            let group = staged[0]["group_id"].as_u64().unwrap();
            let review = harness.call("editor_stage_review", json!({"group_id": group}));
            assert!(!review.as_array().unwrap().is_empty());
            // An agent cannot accept its own suggestion.
            let accept = harness.request(
                "tools/call",
                json!({"name": "editor_cmd_stage_accept", "arguments": {"group": group}}),
            );
            assert_eq!(accept["isError"], true, "{accept}");
            harness.call(
                "tasks_update",
                json!({"id": task, "state": "review", "note": format!("Placed two crates beside the lamp; staged group {group}.")}),
            );
            (placed, group)
        });

        // The person sees the suggestion in the level, staged and theirs to decide.
        let level = studio.world.level.as_ref().unwrap();
        assert_eq!(level.doc.actors().count(), before + 2);
        for guid in &placed {
            let guid = mer_editor_world::parse_guid(guid).unwrap();
            assert!(level.doc.actor(guid).is_some());
        }
        let staged = studio.editing.core.transactions.staged_groups();
        assert_eq!(staged.len(), 1);
        assert_eq!(staged[0].group.0, group);
        assert_eq!(staged[0].author.kind, ParticipantKind::Agent);
        assert_eq!(staged[0].author.name, "claude-code");
        assert_eq!(staged[0].author.agent_run, Some(format!("task-{task}")));
        assert!(studio
            .toasts
            .iter()
            .any(|toast| toast.text.contains("staged a change")));
        assert!(studio
            .serve
            .recent
            .iter()
            .any(|served| served.tool == "editor_invoke" && served.outcome == Ok(true)));
        assert!(studio
            .serve
            .recent
            .iter()
            .any(|served| served.tool == "editor_cmd_stage_accept" && served.outcome.is_err()));
        studio.project.reload_tasks_now();
        assert_eq!(
            studio.project.task(task).unwrap().state,
            mer_agents::TaskState::Review
        );
        // Every call is in the audit log, under the agent's name.
        let audit = std::fs::read_to_string(root.join(".eucalyptus/audit.jsonl")).unwrap();
        assert!(audit
            .lines()
            .any(|line| line.contains("\"editor_invoke\"") && line.contains("claude-code")));

        // A read-only server neither lists nor runs the studio's tools.
        let at = root.clone();
        let refused = with_frames(&ctx, &mut studio, move || {
            let mut harness = Harness::connect(&at, Grants::read_only());
            assert!(!harness.tools().contains(&"editor_invoke".to_string()));
            harness.request(
                "tools/call",
                json!({"name": "editor_invoke", "arguments": {"id": "world_editor.place", "args": {}}}),
            )
        });
        assert_eq!(refused["isError"], true);
        assert!(refused["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("editor.drive"));

        // The person accepts it: the crates stay, and nothing waits for review.
        studio
            .edit(None, "stage.accept", json!({"group": group}))
            .unwrap();
        assert!(studio.editing.core.transactions.staged_groups().is_empty());
        assert_eq!(
            studio.world.level.as_ref().unwrap().doc.actors().count(),
            before + 2
        );

        // They stop serving: the tools go at once.
        studio.settings.serve_agents = false;
        frame(&ctx, &mut studio);
        assert!(!studio.serve.serving());
        let at = root.clone();
        let status = with_frames(&ctx, &mut studio, move || {
            let mut harness = Harness::connect(&at, Grants::all());
            assert!(!harness.tools().contains(&"editor_invoke".to_string()));
            harness.call("editor_status", json!({}))
        });
        assert_eq!(status["studio"], "not_serving");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A stand-in for cargo and the game: records what Play launched and sent, and plays back
    /// the events a test pushes.
    #[derive(Default)]
    struct Game {
        launched: Vec<String>,
        events: std::collections::VecDeque<mer_editor_core::pie::RunEvent>,
        sent: Vec<String>,
    }

    type GameHandle = std::sync::Arc<std::sync::Mutex<Game>>;

    struct Launcher(GameHandle);
    struct Run(GameHandle);

    impl mer_editor_core::pie::PieLauncher for Launcher {
        fn launch(
            &mut self,
            _: &mer_editor_core::pie::PieTarget,
            args: Vec<String>,
        ) -> Result<Box<dyn mer_editor_core::pie::PieRun>, String> {
            self.0.lock().unwrap().launched.push(args.join(" "));
            Ok(Box::new(Run(std::sync::Arc::clone(&self.0))))
        }
    }

    impl mer_editor_core::pie::PieRun for Run {
        fn poll(&mut self) -> Vec<mer_editor_core::pie::RunEvent> {
            self.0.lock().unwrap().events.drain(..).collect()
        }
        fn send(&mut self, command: mer_editor_core::pie::PieCommand) -> Result<(), String> {
            self.0.lock().unwrap().sent.push(command.line());
            Ok(())
        }
        fn kill(&mut self) {}
    }

    #[test]
    fn an_agent_starts_and_stops_a_simulate_session_through_the_served_studio() {
        use mer_editor_core::pie::protocol::{bye_line, Hello};
        use mer_editor_core::pie::{PieState, RunEvent};

        // A project with one game, whose folder holds the sample level.
        let root = std::env::temp_dir().join(format!("mer_serve_play_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let game = root.join("engine/games/demo-game");
        copy_dir(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../content/world/sample"),
            &game.join("world/sample"),
        );
        std::fs::write(
            game.join("Cargo.toml"),
            "[package]\nname = \"demo_game\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        let ctx = egui::Context::default();
        let mut studio = Studio::new(&ctx, &root);
        let handle = GameHandle::default();
        crate::play::use_launcher(&mut studio, Box::new(Launcher(handle.clone())));
        studio.serve.allow = true;
        studio.settings.serve_agents = true;
        let level = mer_editor_world::find_levels(&root)
            .into_iter()
            .find(|level| level.world == "sample")
            .unwrap();
        crate::pages::world::open_level(&mut studio, level);
        frame(&ctx, &mut studio);

        // The agent changes the level, then starts Simulate: the studio saves the level
        // first, as it does when the person presses Play.
        let at = root.clone();
        let started = with_frames(&ctx, &mut studio, move || {
            let mut harness = Harness::connect(&at, Grants::all());
            let tools = harness.tools();
            for tool in [
                "editor_cmd_pie_start",
                "editor_cmd_pie_status",
                "editor_cmd_pie_stop",
            ] {
                assert!(tools.contains(&tool.to_string()), "{tool} is served");
            }
            harness.call(
                "editor_cmd_world_editor_place",
                json!({"asset": "box", "transforms": [{"position": [3, 1, 3]}]}),
            );
            harness.call("editor_cmd_pie_start", json!({"mode": "simulate_only"}))
        });
        assert_eq!(started["result"]["state"], "building", "{started}");
        assert!(
            !studio.world.level.as_ref().unwrap().doc.is_dirty(),
            "pie.start saved the agent's level first"
        );
        let launched = handle.lock().unwrap().launched.clone();
        assert_eq!(launched.len(), 1);
        assert!(launched[0].contains("--pie-mode simulate"), "{launched:?}");

        // The game builds and says hello.
        {
            let mut game = handle.lock().unwrap();
            game.events
                .push_back(RunEvent::Built { exe: "demo".into() });
            game.events.push_back(RunEvent::Started {
                command: "demo --pie".into(),
            });
            game.events.push_back(RunEvent::Line {
                line: Hello {
                    game: "Demo Game".into(),
                    window: false,
                    pause: true,
                    step: true,
                    start: "player_start".into(),
                    level: None,
                    tick_hz: Some(60),
                    note: String::new(),
                }
                .line(),
                stderr: false,
            });
        }
        frame(&ctx, &mut studio);
        assert_eq!(
            studio.editing.core.pie.status().unwrap().state,
            PieState::Running
        );

        // The agent reads the session and stops it.
        let at = root.clone();
        let (status, stopping) = with_frames(&ctx, &mut studio, move || {
            let mut harness = Harness::connect(&at, Grants::all());
            let status = harness.call("editor_cmd_pie_status", json!({}));
            (status, harness.call("editor_cmd_pie_stop", json!({})))
        });
        assert_eq!(status["result"]["state"], "running", "{status}");
        assert!(stopping["result"].is_object(), "{stopping}");
        assert_eq!(
            handle.lock().unwrap().sent.last().map(String::as_str),
            Some("stop")
        );
        {
            let mut game = handle.lock().unwrap();
            game.events.push_back(RunEvent::Line {
                line: bye_line(0, "stopped"),
                stderr: false,
            });
            game.events.push_back(RunEvent::Exited { code: Some(0) });
        }
        frame(&ctx, &mut studio);
        assert_eq!(
            studio.editing.core.pie.status().unwrap().state,
            PieState::Stopped
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_rejected_suggestion_leaves_the_level_as_it_was() {
        let root = project("reject");
        let ctx = egui::Context::default();
        let mut studio = Studio::new(&ctx, &root);
        studio.serve.allow = true;
        studio.settings.serve_agents = true;
        let level = mer_editor_world::find_levels(&root)
            .into_iter()
            .find(|level| level.world == "sample")
            .unwrap();
        crate::pages::world::open_level(&mut studio, level);
        frame(&ctx, &mut studio);
        let before = studio.world.level.as_ref().unwrap().doc.snapshot().hash;
        let at = root.clone();
        let group = with_frames(&ctx, &mut studio, move || {
            let mut harness = Harness::connect(&at, Grants::all());
            harness.call(
                "editor_cmd_world_editor_place",
                json!({"asset": "point_light", "transforms": [{"position": [0, 3, 0]}]}),
            );
            harness.call("editor_stage_list", json!({}))[0]["group_id"]
                .as_u64()
                .unwrap()
        });
        assert_ne!(
            studio.world.level.as_ref().unwrap().doc.snapshot().hash,
            before
        );
        studio
            .edit(None, "stage.reject", json!({"group": group}))
            .unwrap();
        assert_eq!(
            studio.world.level.as_ref().unwrap().doc.snapshot().hash,
            before
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}
