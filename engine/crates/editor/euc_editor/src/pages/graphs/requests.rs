//! Ask an agent: Explain and Generate file a task on the board for the person's own agent
//! with the graph attached. The studio calls no model. A graph the agent returns waits as a
//! proposal: it opens as its own tab drawn as changes against the graph, and changes nothing
//! until a person presses Apply (one undo step) or Discard.

use std::time::{Duration, Instant};

use egui::Ui;
use euc_agents::{TaskChange, TaskKind, TaskMeta};
use euc_editor_graph::commands::ApplyChanges;
use euc_editor_graph::request::{self, Request, RequestKind, RequestState};
use euc_editor_graph::{Graph, NodeId};

use crate::studio::{Command, Studio};
use crate::theme::{size, Palette};
use crate::widgets::{self, Tone};

/// How often the page looks for answers.
const SCAN_EVERY: Duration = Duration::from_secs(2);

/// The requests the project holds, rescanned every few seconds.
#[derive(Default)]
pub(crate) struct Requests {
    /// The person's words for the next request.
    pub ask: String,
    known: Vec<Request>,
    scanned: Option<Instant>,
}

impl Requests {
    pub fn refresh(&mut self, root: &std::path::Path, force: bool) {
        if force || self.scanned.is_none_or(|at| at.elapsed() >= SCAN_EVERY) {
            self.known = request::list(root, None);
            self.scanned = Some(Instant::now());
        }
    }

    /// Requests about `asset`, newest first.
    pub fn about(&self, asset: &str) -> Vec<&Request> {
        let mut out: Vec<&Request> = self
            .known
            .iter()
            .filter(|r| r.record.asset == asset)
            .collect();
        out.reverse();
        out
    }

    /// The open request whose proposal is the file `path`.
    pub fn of_proposal(&self, path: &str) -> Option<&Request> {
        self.known
            .iter()
            .find(|r| r.proposal.as_deref() == Some(path))
    }
}

/// What the section asked for.
pub(crate) enum Action {
    File(RequestKind),
    Review(String),
    OpenTask(u64),
}

/// The "Ask an agent" section of the detail panel.
pub(crate) fn section(
    ui: &mut Ui,
    requests: &mut Requests,
    asset: &str,
    selection: &[NodeId],
    p: &Palette,
) -> Option<Action> {
    let mut action = None;
    widgets::section(ui, "Ask an agent");
    widgets::paragraph(
        ui,
        "Files a task on the board with this graph attached, for your own agent. The studio calls no model. A graph your agent sends back waits here until you apply it.",
        p.text3,
    );
    ui.add_space(6.0);
    widgets::text_box(
        ui,
        &mut requests.ask,
        "What to explain, or what should change",
        3,
    );
    if !selection.is_empty() {
        widgets::text(
            ui,
            &format!(
                "About the {} selected {}.",
                selection.len(),
                if selection.len() == 1 {
                    "node"
                } else {
                    "nodes"
                }
            ),
            size::SMALL,
            p.text3,
        );
    }
    ui.add_space(6.0);
    let has_ask = !requests.ask.trim().is_empty();
    ui.horizontal(|ui| {
        if widgets::button(ui, Tone::Secondary, None, "Explain")
            .on_hover_text("File a task asking your agent to explain this graph")
            .clicked()
        {
            action = Some(Action::File(RequestKind::Explain));
        }
        let generate = ui
            .add_enabled_ui(has_ask, |ui| {
                widgets::button(ui, Tone::Secondary, None, "Generate")
            })
            .inner;
        let generate = if has_ask {
            generate.on_hover_text("File a task asking your agent for a changed graph to review")
        } else {
            generate.on_disabled_hover_text("Say what should change first")
        };
        if generate.clicked() {
            action = Some(Action::File(RequestKind::Generate));
        }
    });
    let mine = requests.about(asset);
    if !mine.is_empty() {
        ui.add_space(10.0);
        for request in mine.into_iter().take(6) {
            let record = &request.record;
            let what = match record.kind {
                RequestKind::Explain => "Explain",
                RequestKind::Generate => "Generate",
            };
            let state = match (record.state, record.kind, &request.proposal) {
                (RequestState::Applied, ..) => "applied",
                (RequestState::Discarded, ..) => "discarded",
                (_, RequestKind::Generate, Some(_)) => "proposal ready",
                (_, RequestKind::Generate, None) => "waiting for a graph",
                (_, RequestKind::Explain, _) => "answer on the task",
            };
            ui.horizontal(|ui| {
                let label = format!("#{} {what} · {state}", record.task);
                if ui
                    .link(egui::RichText::new(label).size(size::SMALL).color(p.text2))
                    .on_hover_text(if record.ask.is_empty() {
                        "Open the task".to_string()
                    } else {
                        record.ask.clone()
                    })
                    .clicked()
                {
                    action = Some(Action::OpenTask(record.task));
                }
                if request.awaits_review() {
                    if let Some(proposal) = &request.proposal {
                        if widgets::button(ui, Tone::Primary, None, "Review")
                            .on_hover_text("Open the proposed graph, drawn as changes to this one")
                            .clicked()
                        {
                            action = Some(Action::Review(proposal.clone()));
                        }
                    }
                }
            });
        }
    }
    action
}

/// Runs what the section asked for.
pub(crate) fn act(studio: &mut Studio, asset: &str, selection: &[NodeId], action: Action) {
    match action {
        Action::File(kind) => file(studio, asset, kind, selection),
        Action::Review(path) => super::open(studio, &path),
        Action::OpenTask(id) => studio.run(Command::OpenTask(id)),
    }
}

/// Files a request: its files under `.eucalyptus/graph-requests/`, then the task.
fn file(studio: &mut Studio, asset: &str, kind: RequestKind, selection: &[NodeId]) {
    let graph: Graph = match studio.graphs.docs.graph(asset) {
        Ok(graph) => graph,
        Err(error) => return studio.toast_failure(format!("The task was not filed. {error}")),
    };
    let text = match studio.graphs.docs.export(asset) {
        Ok(text) => text,
        Err(error) => return studio.toast_failure(format!("The task was not filed. {error}")),
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let ask = studio.graphs.requests.ask.clone();
    let draft = request::draft(&graph, &text, kind, selection, &ask, now);
    let root = studio.project.root.clone();
    if let Err(error) = request::write(&root, &draft) {
        return studio.toast_failure(format!("The task was not filed. {error}"));
    }
    let meta = TaskMeta {
        labels: vec!["graph".into()],
        origin: "Graphs page".into(),
        attachments: draft.attachments(),
        write_set: draft.write_set(),
        ..TaskMeta::default()
    };
    let task_kind = match kind {
        RequestKind::Explain => TaskKind::Doc,
        RequestKind::Generate => TaskKind::Content,
    };
    match studio
        .project
        .create_task_with(&draft.title, &draft.intent, task_kind, meta)
    {
        Ok(id) => {
            let mut filed = draft.request.clone();
            filed.record.task = id;
            if let Err(error) = request::save(&root, &filed) {
                tracing::warn!(target: "euc.editor", %error, "A graph request's record was not saved");
            }
            studio.graphs.requests.ask.clear();
            studio.graphs.requests.refresh(&root, true);
            studio.toast(match kind {
                RequestKind::Explain => {
                    format!("Filed task #{id}. Your agent answers on the task.")
                }
                RequestKind::Generate => format!(
                    "Filed task #{id}. A graph your agent sends back shows here for review."
                ),
            });
        }
        Err(error) => {
            request::remove(&root, &draft.request);
            studio.toast_failure(format!("The task was not filed. {error}"));
        }
    }
}

/// Applies a proposal's changes to its graph as one undo step, then closes the proposal.
pub(crate) fn apply(ctx: &egui::Context, studio: &mut Studio, proposal: &str) {
    let root = studio.project.root.clone();
    studio.graphs.requests.refresh(&root, true);
    let Some(request) = studio.graphs.requests.of_proposal(proposal).cloned() else {
        return studio.toast_failure("This proposal's request is gone, so it was not applied.");
    };
    let target = request.record.asset.clone();
    if let Err(error) = studio.graphs.docs.load(&target) {
        return studio.toast_failure(format!("The proposal was not applied. {error}"));
    }
    let command = ApplyChanges {
        asset: target.clone(),
        base: request.base(),
        changed: proposal.to_string(),
    };
    match studio.edit_command(Some(ctx), &command) {
        Ok(invoked) => {
            let summary = invoked.result["summary"]
                .as_str()
                .unwrap_or("changes")
                .to_string();
            close(
                studio,
                &request,
                RequestState::Applied,
                &format!("Applied the proposal to {target}: {summary}."),
            );
            super::open(studio, &target);
            studio.toast(format!(
                "Applied the proposal from task #{}: {summary}. Ctrl Z takes it back.",
                request.record.task
            ));
        }
        Err(error) => {
            let text = error.to_string();
            let text = text.split_once(": ").map_or(text.as_str(), |(_, why)| why);
            studio.toast_failure(format!(
                "The proposal was not applied: {}",
                text.trim_end_matches('.')
            ));
        }
    }
}

/// Puts a proposal aside without applying it.
pub(crate) fn discard(studio: &mut Studio, proposal: &str) {
    let root = studio.project.root.clone();
    studio.graphs.requests.refresh(&root, true);
    let Some(request) = studio.graphs.requests.of_proposal(proposal).cloned() else {
        return;
    };
    close(
        studio,
        &request,
        RequestState::Discarded,
        "Discarded the proposal.",
    );
    studio.toast(format!(
        "Discarded the proposal from task #{}",
        request.record.task
    ));
}

/// Records the outcome, notes it on the task, and closes the proposal's tab.
fn close(studio: &mut Studio, request: &Request, state: RequestState, note: &str) {
    let root = studio.project.root.clone();
    let mut done = request.clone();
    done.record.state = state;
    if let Err(error) = request::save(&root, &done) {
        tracing::warn!(target: "euc.editor", %error, "A graph request's record was not saved");
    }
    if done.record.task != 0 {
        let _ = studio.project.update_task(
            done.record.task,
            TaskChange {
                note: Some(note.to_string()),
                ..TaskChange::default()
            },
        );
    }
    if let Some(path) = &request.proposal {
        studio.graphs.docs.close(path);
        studio.graphs.views.remove(path);
        studio.graphs.tabs.retain(|tab| tab != path);
        if studio.graphs.active.as_deref() == Some(path.as_str()) {
            studio.graphs.active = Some(request.record.asset.clone());
        }
    }
    studio.graphs.requests.refresh(&root, true);
}
