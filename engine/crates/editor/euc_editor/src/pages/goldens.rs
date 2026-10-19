//! Goldens: the images the screenshot gates compare against, and the proposals that would
//! change them, each beside the approved golden with the FLIP heatmap between them.
//!
//! Agents propose goldens on a task (verification spec, "Goldens"). A proposal is approved only
//! after a person has marked its task done, and only by a person, so each task's proposals sit
//! under its state: approve the task here or on Tasks once its images look right, then approve
//! its goldens one by one or all at once. Approving writes the golden and its approval record
//! through `euc_verify`'s store (`crate::goldens`). Rejecting closes a proposal and keeps the
//! reason in its file.

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{channel, Receiver, TryRecvError};

use egui::{pos2, vec2, Color32, ColorImage, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui};
use euc_agents::{is_person, task_ref, Task, TaskChange, TaskState};
use euc_verify::golden::NoTasksDone;
use euc_verify::{
    Artefact, Comparison, FsGoldenStore, GoldenEntry, Proposal, ProposalStatus, VerifySettings,
};

use crate::icons::Icon;
use crate::shell::{self, harness_name};
use crate::studio::{Command, Page, Studio};
use crate::theme::{self, radius, size, Palette};
use crate::widgets::{self, Tone};

/// The verification spec's section on goldens.
const SPEC: &str = "docs/game-engine/modules/ai-tooling/verification.md#goldens";

/// Pictures read at once, off the UI thread.
const READS: usize = 3;

/// Proposals whose pictures stay in memory.
const KEEP: usize = 40;

/// Which proposals the page lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    /// Pending proposals, by task.
    #[default]
    Waiting,
    /// The goldens the gates compare against now.
    Approved,
    /// Proposals approved or rejected.
    Closed,
}

#[derive(Default)]
pub struct State {
    pub view: View,
    /// The task whose proposals show; `None` for every task.
    pub task: Option<u64>,
    /// The task whose Approve was clicked once.
    confirm_task: Option<u64>,
    /// The task whose "Approve all" was clicked once.
    confirm_all: Option<u64>,
    /// The proposal being rejected and the reason typed for it.
    rejecting: Option<(String, String)>,
    /// The picture shown large: its key and which of its sides.
    zoom: Option<(String, usize)>,
    pictures: Pictures,
    /// Approvals under way, off the UI thread: each writes a golden and its record.
    approving: Option<Approving>,
}

struct Approving {
    count: usize,
    done: Receiver<Result<usize, String>>,
}

/// Takes in finished approvals: rereads the goldens and says how it went.
fn finish_approving(ctx: &egui::Context, studio: &mut Studio) {
    let Some(approving) = &studio.goldens.approving else {
        return;
    };
    let result = match approving.done.try_recv() {
        Ok(result) => result,
        Err(TryRecvError::Empty) => {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        Err(TryRecvError::Disconnected) => Err("the approval stopped".to_string()),
    };
    studio.goldens.approving = None;
    studio.project.refresh_goldens_now();
    match result {
        Ok(1) => studio.toast("Approved the golden"),
        Ok(n) => studio.toast(format!("Approved {n} goldens")),
        Err(err) => studio.toast_failure(format!("Not approved: {err}")),
    }
}

/// One task's proposals, as the page groups them.
struct Group {
    /// The task string the proposals carry.
    reference: String,
    id: Option<u64>,
    proposals: Vec<Proposal>,
}

/// Where a group's task stands, and so whether its goldens may be approved.
enum Standing {
    /// No task on the board has this number.
    Missing,
    /// Not in review yet: an agent is still on it.
    Working(TaskState),
    /// In review: a person approves it once the images look right.
    Review,
    /// Marked done by this person. Its goldens may be approved.
    Done(String),
    /// Marked done without a person's name.
    Unnamed(String),
    Cancelled,
}

impl Standing {
    fn of(task: Option<&Task>) -> Self {
        let Some(task) = task else {
            return Standing::Missing;
        };
        match task.state {
            TaskState::Review => Standing::Review,
            TaskState::Cancelled => Standing::Cancelled,
            TaskState::Done => match task.approved_by().map(str::trim) {
                Some(by) if is_person(by) => Standing::Done(by.to_string()),
                by => Standing::Unnamed(by.unwrap_or_default().to_string()),
            },
            state => Standing::Working(state),
        }
    }
}

/// What a click asked for.
enum Act {
    Filter(Option<u64>),
    ConfirmTask(u64),
    ApproveTask(u64, usize),
    ConfirmAll(u64),
    Cancel,
    Approve(Vec<String>, Option<u64>),
    StartReject(String),
    Reject(String, String),
    Zoom(String, usize),
    Run(Command),
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    finish_approving(ui.ctx(), studio);
    let goldens = studio.project.goldens.clone();
    studio.goldens.pictures.frame += 1;
    studio.goldens.pictures.receive(ui.ctx());

    let pending: Vec<&Proposal> = goldens
        .proposals
        .iter()
        .filter(|p| p.is_pending())
        .collect();
    let closed = goldens.proposals.len() - pending.len();
    let tasks = {
        let mut tasks: Vec<&str> = pending.iter().map(|p| p.task.as_str()).collect();
        tasks.sort();
        tasks.dedup();
        tasks.len()
    };
    let subtitle = if goldens.proposals.is_empty() && goldens.approved.is_empty() {
        "What the screenshot gates compare against. Agents propose goldens; a person approves them."
            .to_string()
    } else {
        let mut parts = Vec::new();
        if !pending.is_empty() {
            parts.push(format!(
                "{} waiting on {} {}",
                pending.len(),
                tasks,
                if tasks == 1 { "task" } else { "tasks" }
            ));
        }
        parts.push(format!("{} approved", goldens.approved.len()));
        format!(
            "{}. A golden changes only when a person approves it, after its task is done.",
            parts.join(" · ")
        )
    };
    let mut act = None;
    shell::header(ui, "Goldens", &subtitle, |ui| {
        if widgets::button(ui, Tone::Secondary, Some(Icon::Refresh), "Refresh")
            .on_hover_text("Reread goldens/ and verify/golden-proposals/")
            .clicked()
        {
            act = Some(Act::Run(Command::Refresh));
        }
        if widgets::button(ui, Tone::Ghost, Some(Icon::Book), "How goldens work")
            .on_hover_text(SPEC)
            .clicked()
        {
            act = Some(Act::Run(Command::Copy(SPEC.to_string(), "the spec's path")));
        }
    });
    if let Some(error) = &goldens.error {
        ui.horizontal(|ui| {
            ui.add_space(28.0);
            widgets::text(
                ui,
                &format!("Some goldens did not read: {error}"),
                size::SMALL,
                p.danger,
            );
        });
    }

    ui.horizontal(|ui| {
        ui.add_space(28.0);
        let waiting = format!("Waiting {}", pending.len());
        let approved = format!("Approved {}", goldens.approved.len());
        let closed_label = format!("Closed {closed}");
        let mut view = studio.goldens.view;
        if widgets::segmented(
            ui,
            &mut view,
            &[
                (View::Waiting, waiting.as_str()),
                (View::Approved, approved.as_str()),
                (View::Closed, closed_label.as_str()),
            ],
        ) {
            studio.goldens.view = view;
        }
        if view != View::Approved {
            ui.add_space(12.0);
            let mut ids: Vec<u64> = goldens
                .proposals
                .iter()
                .filter(|p| p.is_pending() == (view == View::Waiting))
                .filter_map(|p| task_ref(&p.task))
                .collect();
            ids.sort_unstable();
            ids.dedup();
            if ids.len() > 1 || studio.goldens.task.is_some_and(|id| !ids.contains(&id)) {
                if widgets::chip(ui, "Every task", studio.goldens.task.is_none()).clicked() {
                    act = Some(Act::Filter(None));
                }
                for id in ids {
                    if widgets::chip(ui, &format!("#{id}"), studio.goldens.task == Some(id))
                        .on_hover_text(
                            studio
                                .project
                                .task(id)
                                .map_or("Not on the board", |task| task.title.as_str()),
                        )
                        .clicked()
                    {
                        act = Some(Act::Filter(Some(id)));
                    }
                }
            }
        }
    });
    ui.add_space(10.0);

    let view = studio.goldens.view;
    egui::ScrollArea::vertical()
        .id_salt("goldens")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin {
                    left: 28,
                    right: 24,
                    top: 0,
                    bottom: 24,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let found = match view {
                        View::Waiting => waiting(ui, studio, &goldens),
                        View::Approved => approved(ui, studio, &goldens),
                        View::Closed => closed_list(ui, studio, &goldens),
                    };
                    if found.is_some() {
                        act = found;
                    }
                });
        });
    if let Some(found) = zoom(ui.ctx(), studio) {
        act = Some(found);
    }
    studio.goldens.pictures.trim();
    if let Some(act) = act {
        run(studio, act);
    }
}

/// Pending proposals grouped by task, the filtered task's alone when there is one.
fn groups(goldens: &crate::goldens::Goldens, pending: bool, task: Option<u64>) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    for proposal in goldens
        .proposals
        .iter()
        .filter(|p| p.is_pending() == pending)
    {
        let id = task_ref(&proposal.task);
        if task.is_some() && id != task {
            continue;
        }
        match out
            .iter_mut()
            .find(|group| group.id == id && (id.is_some() || group.reference == proposal.task))
        {
            Some(group) => group.proposals.push(proposal.clone()),
            None => out.push(Group {
                reference: proposal.task.clone(),
                id,
                proposals: vec![proposal.clone()],
            }),
        }
    }
    out
}

fn waiting(ui: &mut Ui, studio: &mut Studio, goldens: &crate::goldens::Goldens) -> Option<Act> {
    let groups = groups(goldens, true, studio.goldens.task);
    if groups.is_empty() {
        let hint = if goldens.approved.is_empty() {
            "When a screenshot gate has no golden, or a picture changes on purpose, an agent proposes the new shots on a task with euc-verify golden propose-shots. They wait here for you."
        } else {
            "Every proposal has been approved or rejected. A gate's next change on purpose shows up here, on its task."
        };
        widgets::empty_state(ui, Icon::Image, "No goldens waiting", hint);
        return None;
    }
    let mut act = None;
    for group in &groups {
        if let Some(found) = task_panel(ui, studio, group) {
            act = Some(found);
        }
        ui.add_space(10.0);
        let may = match &studio.goldens.approving {
            Some(approving) => Err(format!("Approving {} now", approving.count)),
            None => approvable(studio, group),
        };
        for proposal in &group.proposals {
            if let Some(found) = proposal_card(ui, studio, goldens, proposal, Some(&may)) {
                act = Some(found);
            }
            ui.add_space(10.0);
        }
        ui.add_space(14.0);
    }
    act
}

/// Whether the person at the studio may approve a group's goldens now, and if not, why.
fn approvable(studio: &Studio, group: &Group) -> Result<(), String> {
    let id = group.id.ok_or_else(|| {
        format!(
            "\"{}\" names no task on the board, so nobody can approve these",
            group.reference
        )
    })?;
    match Standing::of(studio.project.task(id)) {
        Standing::Done(_) => studio.project.may_approve_goldens(id),
        Standing::Missing => Err(format!("Task #{id} is not on the board")),
        Standing::Unnamed(_) => Err(format!(
            "Task #{id} was marked done without a person's name. Reopen it on Tasks and approve it under yours."
        )),
        Standing::Cancelled => Err(format!("Task #{id} was cancelled")),
        Standing::Working(_) | Standing::Review => Err(format!(
            "Approve task #{id} first: a golden changes only after a person marks its task done"
        )),
    }
}

/// The task a group waits on: its title, where it stands, and what to do next.
fn task_panel(ui: &mut Ui, studio: &Studio, group: &Group) -> Option<Act> {
    let p = studio.palette;
    let task = group.id.and_then(|id| studio.project.task(id));
    let standing = Standing::of(task);
    let count = group.proposals.len();
    let goldens = if count == 1 { "golden" } else { "goldens" };
    let mut act = None;
    egui::Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(radius::CARD)
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let title = match (task, group.id) {
                    (Some(task), _) => format!("#{} {}", task.id, task.title),
                    (None, Some(id)) => format!("Task #{id}"),
                    (None, None) => format!("Task \"{}\"", group.reference),
                };
                widgets::strong(ui, &title, size::HEADING);
                if let Some(task) = task {
                    widgets::pill(ui, task.state.label(), p.state(task.state));
                }
                widgets::text(
                    ui,
                    &format!("{count} proposed {goldens}"),
                    size::SMALL,
                    p.text2,
                );
            });
            ui.add_space(4.0);
            let line = match &standing {
                Standing::Missing => format!(
                    "No task on the board is {}. A proposal is approved only after its task is done, so these wait until the task is filed, or are rejected.",
                    group.reference
                ),
                Standing::Working(state) => format!(
                    "{}: an agent is still on it. Once it moves to review, look through the images below and approve the task; then approve its goldens.",
                    state.label()
                ),
                Standing::Review => format!(
                    "Look through the {count} {goldens} below. When they show what the game should look like, approve the task: that marks it done under your name. Then approve its goldens."
                ),
                Standing::Done(by) => format!(
                    "Marked done by {by}. Approve its goldens to make them what the gates compare against, or reject any that look wrong."
                ),
                Standing::Unnamed(by) => format!(
                    "Marked done by {}, which is not a person's name, so its goldens cannot be approved. Reopen it on Tasks and approve it under your name.",
                    if by.is_empty() { "nobody".to_string() } else { harness_name(by) }
                ),
                Standing::Cancelled => "The task was cancelled. Reject its proposals, or reopen it on Tasks.".to_string(),
            };
            widgets::paragraph(ui, &line, p.text2);
            ui.add_space(8.0);
            let Some(id) = group.id else { return };
            if studio.goldens.confirm_task == Some(id) {
                act = confirm_task(ui, studio, id, count);
                return;
            }
            if studio.goldens.confirm_all == Some(id) {
                act = confirm_all(ui, studio, id, group);
                return;
            }
            if let Some(approving) = &studio.goldens.approving {
                ui.horizontal(|ui| {
                    ui.spinner();
                    widgets::text(
                        ui,
                        &format!(
                            "Approving {} {}: each becomes a golden with its approval record.",
                            approving.count,
                            if approving.count == 1 { "golden" } else { "goldens" }
                        ),
                        size::SMALL + 0.5,
                        p.text2,
                    );
                });
                return;
            }
            ui.horizontal_wrapped(|ui| {
                match &standing {
                    Standing::Review => match studio.project.may_approve(id) {
                        Ok(()) if is_person(studio.project.person.trim()) => {
                            if widgets::button(ui, Tone::Primary, Some(Icon::Check), &format!("Approve task #{id}"))
                                .on_hover_text("Marks the task done under your name. Its goldens can be approved after that.")
                                .clicked()
                            {
                                act = Some(Act::ConfirmTask(id));
                            }
                        }
                        refused => {
                            let why = refused.err().unwrap_or_else(|| {
                                "Approving records who did it. Add your name in Settings, under Studio.".to_string()
                            });
                            ui.add_enabled_ui(false, |ui| {
                                widgets::button(ui, Tone::Primary, Some(Icon::Check), &format!("Approve task #{id}"))
                                    .on_disabled_hover_text(&why);
                            });
                            if !is_person(studio.project.person.trim())
                                && widgets::button(ui, Tone::Secondary, Some(Icon::Settings), "Add your name")
                                    .clicked()
                            {
                                act = Some(Act::Run(Command::Go(Page::Settings)));
                            }
                        }
                    },
                    Standing::Done(_) => {
                        let ids: Vec<String> =
                            group.proposals.iter().map(|p| p.id.clone()).collect();
                        let label = format!("Approve all {count} {goldens}");
                        match studio.project.may_approve_goldens(id) {
                            Ok(()) => {
                                if widgets::button(ui, Tone::Primary, Some(Icon::Check), &label)
                                    .on_hover_text("Each becomes the golden for its key, recorded under your name")
                                    .clicked()
                                {
                                    act = Some(if ids.len() == 1 {
                                        Act::Approve(ids, Some(id))
                                    } else {
                                        Act::ConfirmAll(id)
                                    });
                                }
                            }
                            Err(why) => {
                                ui.add_enabled_ui(false, |ui| {
                                    widgets::button(ui, Tone::Primary, Some(Icon::Check), &label)
                                        .on_disabled_hover_text(&why);
                                });
                            }
                        }
                    }
                    _ => {}
                }
                if task.is_some()
                    && widgets::button(ui, Tone::Secondary, None, "Open task")
                        .on_hover_text("Its plan, checks, files and history on Tasks")
                        .clicked()
                {
                    act = Some(Act::Run(Command::OpenTask(id)));
                }
            });
        });
    act
}

/// "Approve #12 as Ollie?", since Done is the record a golden waits for.
fn confirm_task(ui: &mut Ui, studio: &Studio, id: u64, count: usize) -> Option<Act> {
    let p = studio.palette;
    let mut act = None;
    egui::Frame::new()
        .fill(p.accent_soft)
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            widgets::strong(
                ui,
                &format!("Approve task #{id} as {}?", studio.person()),
                size::BODY,
            );
            widgets::text(
                ui,
                "Marks it done under your name, as on Tasks: any generated or third-party files in its batch are approved too. Its goldens wait for your approval after that.",
                size::SMALL,
                p.text2,
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if widgets::button(ui, Tone::Primary, Some(Icon::Check), "Approve task").clicked() {
                    act = Some(Act::ApproveTask(id, count));
                }
                if widgets::button(ui, Tone::Ghost, None, "Cancel").clicked() {
                    act = Some(Act::Cancel);
                }
            });
        });
    act
}

fn confirm_all(ui: &mut Ui, studio: &Studio, id: u64, group: &Group) -> Option<Act> {
    let p = studio.palette;
    let mut act = None;
    egui::Frame::new()
        .fill(p.accent_soft)
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            widgets::strong(
                ui,
                &format!(
                    "Approve {} goldens as {}?",
                    group.proposals.len(),
                    studio.person()
                ),
                size::BODY,
            );
            widgets::text(
                ui,
                "Each becomes the golden its gate compares against, with an approval record naming you, the time and task, and the goldens it replaces.",
                size::SMALL,
                p.text2,
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if widgets::button(ui, Tone::Primary, Some(Icon::Check), "Approve all").clicked() {
                    act = Some(Act::Approve(
                        group.proposals.iter().map(|p| p.id.clone()).collect(),
                        Some(id),
                    ));
                }
                if widgets::button(ui, Tone::Ghost, None, "Cancel").clicked() {
                    act = Some(Act::Cancel);
                }
            });
        });
    act
}

/// The key a proposal's pictures are cached under: they change when its golden does.
fn picture_key(goldens: &crate::goldens::Goldens, proposal: &Proposal) -> String {
    let current = goldens
        .approved
        .iter()
        .find(|entry| entry.key == proposal.key)
        .map_or("-", |entry| entry.hash.as_str());
    format!("{}:{current}", proposal.id)
}

/// One proposal: its key, the proposed image beside the approved golden and the difference
/// between them, and Approve or Reject.
fn proposal_card(
    ui: &mut Ui,
    studio: &mut Studio,
    goldens: &crate::goldens::Goldens,
    proposal: &Proposal,
    may: Option<&Result<(), String>>,
) -> Option<Act> {
    let p = studio.palette;
    let key = picture_key(goldens, proposal);
    let mut act = None;
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            widgets::strong(
                ui,
                &format!("{} / {}", proposal.key.test, proposal.key.variant),
                size::BODY,
            );
            match &proposal.status {
                ProposalStatus::Pending if proposal.replaces.is_none() => {
                    widgets::pill(ui, "First golden", p.running);
                }
                ProposalStatus::Pending => {
                    widgets::pill(ui, "Replaces a golden", p.review);
                }
                ProposalStatus::Approved { by, at_ms } => {
                    widgets::pill(ui, "Approved", p.added)
                        .on_hover_text(format!("By {by}, {}", widgets::ago(*at_ms)));
                }
                ProposalStatus::Rejected { by, reason, at_ms } => {
                    widgets::pill(ui, "Rejected", p.danger)
                        .on_hover_text(format!("By {by}, {}: {reason}", widgets::ago(*at_ms)));
                }
            }
        });
        widgets::meta(
            ui,
            &[
                &format!("Platform {}", proposal.key.platform),
                &format!(
                    "GPU class {}",
                    proposal.key.gpu_class.as_deref().unwrap_or("none")
                ),
                &format!("Config {}", proposal.key.build_config),
            ],
            p.text2,
        );
        widgets::meta(
            ui,
            &[
                &format!("Task {}", proposal.task),
                &format!(
                    "Proposed by {} {}",
                    harness_name(proposal.proposed_by.name()),
                    widgets::ago(proposal.proposed_ms)
                ),
                &proposal.id,
            ],
            p.text3,
        );
        ui.add_space(8.0);
        let shown = studio.goldens.pictures.get(&key);
        let numbers = match shown {
            Some(Shown::Ready { numbers, .. }) => numbers.clone(),
            _ => None,
        };
        let titles = ["Proposed", "Approved golden", "Difference"];
        let absent = [
            "Not an image",
            "No golden yet: approving makes this the first",
            "Nothing to compare until there is a golden",
        ];
        if let Some(which) = three(ui, &p, shown, &titles, &absent) {
            act = Some(Act::Zoom(key.clone(), which));
        }
        if ui.is_rect_visible(ui.min_rect()) {
            let root = studio.project.root.clone();
            let proposal = proposal.clone();
            studio
                .goldens
                .pictures
                .want(&key, move || read_review(&root, &proposal));
        }
        ui.add_space(6.0);
        if let Some(numbers) = &numbers {
            widgets::text(
                ui,
                &numbers.line(),
                size::SMALL,
                if numbers.passed { p.text2 } else { p.review },
            );
        }
        if !proposal.is_pending() {
            return;
        }
        ui.add_space(6.0);
        let rejecting = studio
            .goldens
            .rejecting
            .as_mut()
            .filter(|(id, _)| *id == proposal.id);
        if let Some((_, reason)) = rejecting {
            widgets::text_box(ui, reason, "Why: what is wrong in the picture", 2);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if widgets::button(ui, Tone::Primary, None, "Reject").clicked() {
                    act = Some(Act::Reject(proposal.id.clone(), reason.clone()));
                }
                if widgets::button(ui, Tone::Ghost, None, "Cancel").clicked() {
                    act = Some(Act::Cancel);
                }
            });
            return;
        }
        ui.horizontal(|ui| {
            match may {
                Some(Ok(())) => {
                    if widgets::button(ui, Tone::Secondary, Some(Icon::Check), "Approve")
                        .on_hover_text("Makes this the golden for its key, under your name")
                        .clicked()
                    {
                        act = Some(Act::Approve(
                            vec![proposal.id.clone()],
                            task_ref(&proposal.task),
                        ));
                    }
                }
                Some(Err(why)) => {
                    ui.add_enabled_ui(false, |ui| {
                        widgets::button(ui, Tone::Secondary, Some(Icon::Check), "Approve")
                            .on_disabled_hover_text(why);
                    });
                }
                None => {}
            }
            if widgets::button(ui, Tone::Ghost, None, "Reject")
                .on_hover_text("Closes the proposal and keeps the golden as it is")
                .clicked()
            {
                act = Some(Act::StartReject(proposal.id.clone()));
            }
        });
    });
    act
}

/// Three pictures side by side, or one above the other when narrow. Returns the one clicked.
fn three(
    ui: &mut Ui,
    p: &Palette,
    shown: Option<&Shown>,
    titles: &[&str; 3],
    absent: &[&str; 3],
) -> Option<usize> {
    let gap = 10.0;
    let width = ui.available_width();
    let columns = if width < 560.0 { 1 } else { 3 };
    let cell_w = (width - gap * (columns as f32 - 1.0)) / columns as f32;
    let picture_h = (cell_w * 9.0 / 16.0).min(360.0);
    let cell_h = picture_h + 22.0;
    let rows = 3 / columns;
    let (rect, _) = ui.allocate_exact_size(
        vec2(width, cell_h * rows as f32 + gap * (rows as f32 - 1.0)),
        Sense::hover(),
    );
    let mut clicked = None;
    for which in 0..3 {
        let (column, row) = (which % columns, which / columns);
        let min = rect.min + vec2(column as f32 * (cell_w + gap), row as f32 * (cell_h + gap));
        let title = Rect::from_min_size(min, vec2(cell_w, 18.0));
        ui.painter().text(
            title.left_center(),
            egui::Align2::LEFT_CENTER,
            titles[which],
            theme::strong(size::TINY),
            p.text3,
        );
        let well = Rect::from_min_size(min + vec2(0.0, 22.0), vec2(cell_w, picture_h));
        ui.painter().rect(
            well,
            radius::CONTROL,
            p.raised,
            Stroke::new(1.0, p.border),
            StrokeKind::Inside,
        );
        let texture = match shown {
            Some(Shown::Ready { sides, .. }) => sides[which].as_ref(),
            _ => None,
        };
        match (shown, texture) {
            (_, Some(texture)) => {
                let response = ui
                    .interact(
                        well,
                        ui.id().with(("golden-side", texture.id(), which)),
                        Sense::click(),
                    )
                    .on_hover_cursor(egui::CursorIcon::ZoomIn)
                    .on_hover_text("Show it large");
                picture(ui, texture, well.shrink(1.0));
                if response.clicked() {
                    clicked = Some(which);
                }
            }
            (Some(Shown::Failed(error)), None) if which == 0 => {
                centred(ui, well, &format!("Did not read: {error}"), p.danger);
            }
            (Some(Shown::Ready { .. }), None) => centred(ui, well, absent[which], p.text3),
            _ => centred(ui, well, "Reading…", p.text3),
        }
    }
    clicked
}

fn centred(ui: &Ui, rect: Rect, text: &str, color: Color32) {
    let galley = ui.painter().layout(
        text.to_string(),
        theme::body(size::SMALL),
        color,
        rect.width() - 24.0,
    );
    let at = rect.center() - galley.size() / 2.0;
    ui.painter().galley(at, galley, color);
}

/// A texture fitted inside `rect`, keeping its shape.
fn picture(ui: &Ui, texture: &TextureHandle, rect: Rect) {
    let size = texture.size_vec2();
    let scale = (rect.width() / size.x).min(rect.height() / size.y);
    let shown = Rect::from_center_size(rect.center(), size * scale);
    ui.painter().image(
        texture.id(),
        shown,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    );
}

fn approved(ui: &mut Ui, studio: &mut Studio, goldens: &crate::goldens::Goldens) -> Option<Act> {
    let p = studio.palette;
    if goldens.approved.is_empty() {
        widgets::empty_state(
            ui,
            Icon::Image,
            "No approved goldens yet",
            "A screenshot gate fails with \"no golden\" until a person approves its shots here. Approved goldens live in goldens/, each with who approved it and when.",
        );
        return None;
    }
    let mut act = None;
    let mut test = "";
    for entry in &goldens.approved {
        if entry.key.test != test {
            test = &entry.key.test;
            ui.add_space(6.0);
            widgets::section(ui, &test.to_uppercase());
            ui.add_space(6.0);
        }
        let key = format!("golden:{}", entry.hash);
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let side = 200.0;
                let (rect, response) =
                    ui.allocate_exact_size(vec2(side, side * 9.0 / 16.0), Sense::click());
                ui.painter().rect(
                    rect,
                    radius::CONTROL,
                    p.raised,
                    Stroke::new(1.0, p.border),
                    StrokeKind::Inside,
                );
                match studio.goldens.pictures.get(&key) {
                    Some(Shown::Ready { sides, .. }) => match &sides[0] {
                        Some(texture) => {
                            picture(ui, texture, rect.shrink(1.0));
                            if response.on_hover_cursor(egui::CursorIcon::ZoomIn).clicked() {
                                act = Some(Act::Zoom(key.clone(), 0));
                            }
                        }
                        None => centred(ui, rect, "Not an image", p.text3),
                    },
                    Some(Shown::Failed(error)) => centred(ui, rect, error, p.danger),
                    None => centred(ui, rect, "Reading…", p.text3),
                }
                if ui.is_rect_visible(rect) {
                    let root = studio.project.root.clone();
                    let entry = entry.clone();
                    studio
                        .goldens
                        .pictures
                        .want(&key, move || read_golden(&root, &entry));
                }
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    widgets::strong(ui, &entry.key.variant, size::BODY);
                    widgets::meta(
                        ui,
                        &[
                            &entry.key.platform,
                            entry.key.gpu_class.as_deref().unwrap_or("no GPU"),
                            &entry.key.build_config,
                        ],
                        p.text2,
                    );
                    widgets::meta(
                        ui,
                        &[
                            &format!("Approved by {}", entry.approved_by),
                            &widgets::ago(entry.approved_at_ms),
                            &format!("task {}", entry.task),
                        ],
                        p.text2,
                    );
                    let history = match entry.history.len() {
                        0 => "The first golden for this key".to_string(),
                        1 => "Replaced 1 earlier golden".to_string(),
                        n => format!("Replaced {n} earlier goldens"),
                    };
                    widgets::meta(ui, &[&history, &entry.proposal], p.text3);
                    if let Some(id) = task_ref(&entry.task) {
                        if widgets::button(ui, Tone::Ghost, None, &format!("Open task #{id}"))
                            .clicked()
                        {
                            act = Some(Act::Run(Command::OpenTask(id)));
                        }
                    }
                });
            });
        });
        ui.add_space(8.0);
    }
    act
}

fn closed_list(ui: &mut Ui, studio: &mut Studio, goldens: &crate::goldens::Goldens) -> Option<Act> {
    let groups = groups(goldens, false, studio.goldens.task);
    if groups.is_empty() {
        widgets::empty_state(
            ui,
            Icon::Check,
            "Nothing closed yet",
            "Proposals a person approved or rejected stay listed here, with who and when.",
        );
        return None;
    }
    let mut act = None;
    for group in groups.iter().rev() {
        widgets::section(ui, &format!("TASK {}", group.reference.to_uppercase()));
        ui.add_space(6.0);
        for proposal in group.proposals.iter().rev() {
            if let Some(found) = proposal_card(ui, studio, goldens, proposal, None) {
                act = Some(found);
            }
            ui.add_space(10.0);
        }
    }
    act
}

/// The picture shown large, over the page. Esc or a click outside closes it.
fn zoom(ctx: &egui::Context, studio: &mut Studio) -> Option<Act> {
    let (key, which) = studio.goldens.zoom.clone()?;
    let p = studio.palette;
    let Some(Shown::Ready { sides, .. }) = studio.goldens.pictures.get(&key) else {
        studio.goldens.zoom = None;
        return None;
    };
    let sides = sides.clone();
    let mut act = None;
    let screen = ctx.content_rect();
    let modal = egui::Modal::new(egui::Id::new("golden-zoom"))
        .backdrop_color(Color32::from_black_alpha(if p.dark { 160 } else { 90 }))
        .frame(
            egui::Frame::new()
                .fill(p.surface)
                .stroke(Stroke::new(1.0, p.border_strong))
                .corner_radius(14)
                .shadow(p.float_shadow())
                .inner_margin(egui::Margin::same(16)),
        )
        .show(ctx, |ui| {
            let names = ["Proposed", "Approved golden", "Difference"];
            ui.horizontal(|ui| {
                let mut shown = which;
                let options: Vec<(usize, &str)> = (0..3)
                    .filter(|side| sides[*side].is_some())
                    .map(|side| (side, names[side]))
                    .collect();
                if options.len() > 1 && widgets::segmented(ui, &mut shown, &options) {
                    act = Some(Act::Zoom(key.clone(), shown));
                }
                if options.len() <= 1 {
                    widgets::strong(ui, names[which], size::BODY);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::icon_button(ui, Icon::Close, "Close (Esc)").clicked() {
                        act = Some(Act::Cancel);
                    }
                });
            });
            ui.add_space(10.0);
            if let Some(texture) = &sides[which] {
                let size = texture.size_vec2();
                let room = vec2(screen.width() * 0.86, screen.height() * 0.76);
                let scale = (room.x / size.x).min(room.y / size.y).min(2.0);
                let (rect, _) = ui.allocate_exact_size(size * scale, Sense::hover());
                picture(ui, texture, rect);
                widgets::text(
                    ui,
                    &format!("{} × {} px", size.x as u32, size.y as u32),
                    size::SMALL,
                    p.text3,
                );
            }
        });
    if modal.should_close() {
        act = Some(Act::Cancel);
    }
    act
}

fn run(studio: &mut Studio, act: Act) {
    let state = &mut studio.goldens;
    match act {
        Act::Filter(task) => state.task = task,
        Act::ConfirmTask(id) => {
            state.confirm_task = Some(id);
            state.confirm_all = None;
        }
        Act::ConfirmAll(id) => {
            state.confirm_all = Some(id);
            state.confirm_task = None;
        }
        Act::Cancel => {
            state.confirm_task = None;
            state.confirm_all = None;
            state.rejecting = None;
            state.zoom = None;
        }
        Act::StartReject(id) => state.rejecting = Some((id, String::new())),
        Act::Zoom(key, which) => state.zoom = Some((key, which)),
        Act::Run(command) => studio.run(command),
        Act::ApproveTask(id, count) => {
            state.confirm_task = None;
            let change = TaskChange {
                state: Some(TaskState::Done),
                note: Some(format!(
                    "Approved on Goldens after looking at its {count} proposed {}.",
                    if count == 1 { "golden" } else { "goldens" }
                )),
                ..TaskChange::default()
            };
            match studio.project.update_task(id, change) {
                Ok(()) => studio.toast(format!(
                    "Approved task #{id}. Its goldens can be approved now."
                )),
                Err(err) => studio.toast_failure(format!("Task #{id} did not change. {err}")),
            }
        }
        Act::Approve(ids, task) => {
            state.confirm_all = None;
            if state.approving.is_some() {
                return;
            }
            if let Some(why) = task.and_then(|id| studio.project.may_approve_goldens(id).err()) {
                studio.toast_failure(format!("Not approved: {why}"));
                return;
            }
            // Each approval writes the image and its record, so a batch runs off the UI thread.
            let (root, person) = (
                studio.project.root.clone(),
                studio.project.person.trim().to_string(),
            );
            let (send, done) = channel();
            let count = ids.len();
            std::thread::spawn(move || {
                let _ = send.send(crate::goldens::approve(&root, &ids, &person));
            });
            studio.goldens.approving = Some(Approving { count, done });
        }
        Act::Reject(id, reason) => {
            state.rejecting = None;
            let person = studio.project.author().to_string();
            let result = crate::goldens::reject(&studio.project.root, &id, &person, &reason);
            studio.project.refresh_goldens_now();
            match result {
                Ok(()) => studio.toast(format!("Rejected {id}")),
                Err(err) => studio.toast_failure(format!("Not rejected: {err}")),
            }
        }
    }
}

/// FLIP numbers from comparing a proposal with its golden.
#[derive(Clone, Debug, PartialEq)]
struct Numbers {
    passed: bool,
    mean: Option<f32>,
    p99: Option<f32>,
    max: Option<f32>,
    detail: String,
}

impl Numbers {
    fn of(comparison: &Comparison) -> Self {
        Self {
            passed: comparison.passed,
            mean: comparison.mean,
            p99: comparison.p99,
            max: comparison.max,
            detail: comparison.detail.clone(),
        }
    }

    fn line(&self) -> String {
        let number = |name: &str, value: Option<f32>| value.map(|v| format!("{name} {v:.4}"));
        let mut parts: Vec<String> = [
            number("FLIP mean", self.mean),
            number("p99", self.p99),
            number("max", self.max),
        ]
        .into_iter()
        .flatten()
        .collect();
        parts.push(if self.passed {
            "within the gate's thresholds of the golden".to_string()
        } else {
            "outside the gate's thresholds: the picture changed".to_string()
        });
        if parts.len() == 1 && !self.detail.is_empty() {
            parts.push(self.detail.clone());
        }
        parts.join(" · ")
    }
}

/// What a proposal's or a golden's pictures look like on screen.
enum Shown {
    Ready {
        /// Proposed, golden and difference; or the golden alone, first.
        sides: [Option<TextureHandle>; 3],
        numbers: Option<Numbers>,
    },
    Failed(String),
}

/// Pictures read off the UI thread.
struct Decoded {
    sides: [Option<ColorImage>; 3],
    numbers: Option<Numbers>,
}

type Reading = Receiver<Result<Decoded, String>>;

/// Pictures by key, read in the background a few at a time, and dropped when not drawn for a
/// while.
#[derive(Default)]
struct Pictures {
    ready: HashMap<String, (Shown, u64)>,
    reading: HashMap<String, Reading>,
    frame: u64,
    reads: u64,
}

impl Pictures {
    fn get(&mut self, key: &str) -> Option<&Shown> {
        let frame = self.frame;
        self.ready.get_mut(key).map(|(shown, seen)| {
            *seen = frame;
            &*shown
        })
    }

    /// Starts reading `key` unless it is read or being read, or enough reads are under way.
    fn want(&mut self, key: &str, read: impl FnOnce() -> Result<Decoded, String> + Send + 'static) {
        if self.ready.contains_key(key)
            || self.reading.contains_key(key)
            || self.reading.len() >= READS
        {
            return;
        }
        let (send, receive) = channel();
        std::thread::spawn(move || {
            let _ = send.send(read());
        });
        self.reading.insert(key.to_string(), receive);
    }

    /// Takes in finished reads as textures.
    fn receive(&mut self, ctx: &egui::Context) {
        let mut done = Vec::new();
        for (key, receiver) in &self.reading {
            match receiver.try_recv() {
                Ok(result) => done.push((key.clone(), Some(result))),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => done.push((key.clone(), None)),
            }
        }
        if !self.reading.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        }
        for (key, result) in done {
            self.reading.remove(&key);
            self.reads += 1;
            let shown = match result {
                Some(Ok(decoded)) => {
                    let mut sides: [Option<TextureHandle>; 3] = [None, None, None];
                    for (which, image) in decoded.sides.into_iter().enumerate() {
                        sides[which] = image.map(|image| {
                            ctx.load_texture(
                                format!("golden:{}:{which}", self.reads),
                                image,
                                egui::TextureOptions::LINEAR,
                            )
                        });
                    }
                    Shown::Ready {
                        sides,
                        numbers: decoded.numbers,
                    }
                }
                Some(Err(error)) => Shown::Failed(error),
                None => Shown::Failed("the read stopped".into()),
            };
            self.ready.insert(key, (shown, self.frame));
        }
    }

    /// Drops the pictures drawn longest ago beyond [`KEEP`].
    fn trim(&mut self) {
        if self.ready.len() <= KEEP {
            return;
        }
        let mut seen: Vec<(u64, String)> = self
            .ready
            .iter()
            .map(|(key, (_, seen))| (*seen, key.clone()))
            .collect();
        seen.sort();
        for (_, key) in seen.into_iter().take(self.ready.len() - KEEP) {
            self.ready.remove(&key);
        }
    }
}

fn store(root: &Path) -> FsGoldenStore {
    FsGoldenStore::new(root, NoTasksDone).with_settings(VerifySettings::load(root))
}

/// A proposal's pictures and how it compares with the golden approved now.
fn read_review(root: &Path, proposal: &Proposal) -> Result<Decoded, String> {
    let review = store(root)
        .review(proposal)
        .map_err(|err| err.to_string())?;
    let comparison = review.comparison.as_ref();
    Ok(Decoded {
        sides: [
            image(&review.proposed),
            review.golden.as_ref().and_then(|(_, golden)| image(golden)),
            comparison
                .and_then(|comparison| comparison.heatmap.as_ref())
                .map(fit),
        ],
        numbers: comparison.map(Numbers::of),
    })
}

/// An approved golden's picture.
fn read_golden(root: &Path, entry: &GoldenEntry) -> Result<Decoded, String> {
    let (_, artefact) = store(root)
        .load(&entry.key)
        .map_err(|err| err.to_string())?
        .ok_or("its file is missing from goldens/objects")?;
    Ok(Decoded {
        sides: [image(&artefact), None, None],
        numbers: None,
    })
}

fn image(artefact: &Artefact) -> Option<ColorImage> {
    match artefact {
        Artefact::Image(image) => Some(fit(image)),
        Artefact::Bytes(_) => None,
    }
}

/// Nearest-neighbour shrink so the longest side is at most 1280 pixels: the gates' shots are
/// smaller, so they show at full resolution.
fn fit(image: &euc_verify::Image) -> ColorImage {
    let (width, height) = (image.width.max(1), image.height.max(1));
    let scale = (1280.0 / width.max(height) as f32).min(1.0);
    if scale >= 1.0 {
        return ColorImage::from_rgba_unmultiplied([width as usize, height as usize], &image.rgba);
    }
    let (w, h) = (
        ((width as f32 * scale) as u32).max(1),
        ((height as f32 * scale) as u32).max(1),
    );
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let at = (((y * height / h) * width + x * width / w) * 4) as usize;
            out.extend_from_slice(image.rgba.get(at..at + 4).unwrap_or(&[0, 0, 0, 0]));
        }
    }
    ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &out)
}

/// The sidebar badge: proposals waiting for a person.
pub fn badge(studio: &Studio) -> Option<String> {
    match studio.project.goldens.pending() {
        0 => None,
        n => Some(n.to_string()),
    }
}
