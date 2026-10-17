//! The detail panel for one task, the same on Tasks and on Review: its title and kind, what to
//! do next, its plan, its evidence, a note and its history.

use egui::{pos2, vec2, Align, Layout, Sense, Stroke, Ui};
use mer_agents::{
    task_prompt, Harness, Priority, Risk, Task, TaskChange, TaskKind, TaskState, HARNESSES,
};

use super::evidence::{self, send_back_note, tally, Evidence};
use super::model::{ids, PlanDraft};
use super::{marks, select, selected};
use crate::icons::Icon;
use crate::pages::home::kind_label;
use crate::pages::NO_RUNNER;
use crate::project::HarnessStatus;
use crate::shell::{self, harness_name};
use crate::studio::{Command, Studio};
use crate::theme::{self, size};
use crate::widgets::{self, Tone};

/// A harness counts as holding a task while its last run started this long ago, unfinished.
const RUN_HOLDS_MS: u64 = 6 * 3_600_000;

/// What the panel remembers while one task is open.
#[derive(Default)]
pub struct Detail {
    for_id: Option<u64>,
    note: String,
    /// The title being typed while renaming.
    renaming: Option<String>,
    /// The plan fields being edited.
    plan: Option<PlanDraft>,
    plan_error: Option<String>,
    /// Approve was clicked once; the panel asks "Approve as <name>?".
    confirm_approve: bool,
    /// "Already with <harness>" was clicked once; Run and Copy work now.
    confirm_take: bool,
    /// The harness Copy command is for, by id. Kept from task to task.
    harness: Option<&'static str>,
    evidence: Option<Evidence>,
    review: evidence::Review,
}

/// Esc: let go of what is being edited, else close the panel.
pub fn close_detail(studio: &mut Studio) {
    let d = &mut studio.tasks.detail;
    if d.renaming.take().is_some()
        || d.review.rejecting.take().is_some()
        || d.plan.take().is_some()
        || std::mem::take(&mut d.confirm_approve)
    {
        d.plan_error = None;
        return;
    }
    select(studio, None);
}

/// The harness agent working on the task, when one is: an in-progress task assigned to a
/// harness, or with a run that started recently and has not ended.
pub fn holder(task: &Task, now_ms: u64) -> Option<String> {
    if task.state != TaskState::InProgress {
        return None;
    }
    if let Some(harness) = Harness::find(&task.meta.assignee) {
        return Some(harness.name.to_string());
    }
    let run = task.runs.last()?;
    (run.ended_ms.is_none() && now_ms.saturating_sub(run.started_ms) < RUN_HOLDS_MS)
        .then(|| harness_name(&run.harness))
}

/// Harnesses for the Copy command menu: ready ones first, then installed, then set up.
fn harness_order(statuses: &[HarnessStatus]) -> Vec<HarnessStatus> {
    let mut list: Vec<HarnessStatus> = statuses.to_vec();
    list.sort_by_key(|status| {
        (
            !status.ready_to_launch(),
            status.installed.is_none(),
            !status.configured,
        )
    });
    list
}

pub fn detail(ui: &mut Ui, studio: &mut Studio) {
    let Some(task) = selected(studio)
        .and_then(|id| studio.project.task(id))
        .cloned()
    else {
        return;
    };
    let mut d = std::mem::take(&mut studio.tasks.detail);
    if d.for_id != Some(task.id) {
        d = Detail {
            for_id: Some(task.id),
            harness: d.harness,
            review: evidence::Review {
                thumbs: std::mem::take(&mut d.review.thumbs),
                ..Default::default()
            },
            ..Default::default()
        };
    }
    let person = studio.project.person.trim().to_string();
    let generation = studio.project.generation;
    if !d
        .evidence
        .as_ref()
        .is_some_and(|ev| ev.is_for(&task, generation, &person))
    {
        d.evidence = Some(Evidence::build(&studio.project, &task));
    }
    let change = panel(ui, studio, &mut d, &task);
    studio.tasks.detail = d;
    if let Some(change) = change {
        if let Err(err) = studio.project.update_task(task.id, change) {
            studio.toast_failure(format!("The task did not change. {err}"));
        }
    }
}

fn panel(ui: &mut Ui, studio: &mut Studio, d: &mut Detail, task: &Task) -> Option<TaskChange> {
    let p = studio.palette;
    let mut change: Option<TaskChange> = None;
    if header(ui, studio, d, task, &mut change) {
        select(studio, None);
        return None;
    }

    // State, kind and marks.
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        widgets::pill(ui, task.state.label(), p.state(task.state));
        let mut kind = task.kind;
        egui::ComboBox::from_id_salt(("task-kind", task.id))
            .selected_text(
                egui::RichText::new(kind_label(kind)).font(theme::body(size::SMALL + 0.5)),
            )
            .width(112.0)
            .show_ui(ui, |ui| {
                for option in TaskKind::ALL {
                    ui.selectable_value(&mut kind, option, kind_label(option));
                }
            })
            .response
            .on_hover_text("What kind of work this is");
        if kind != task.kind {
            change = Some(TaskChange {
                kind: Some(kind),
                ..TaskChange::default()
            });
        }
        if task.changes_requested() {
            widgets::pill(ui, "Changes requested", p.review)
                .on_hover_text("A person sent it back from review");
        }
        for (text, color, hint) in marks(task, &p) {
            widgets::pill(ui, text, color).on_hover_text(hint);
        }
    });
    ui.add_space(10.0);

    let evidence = d.evidence.take().expect("built above");
    actions(ui, studio, d, task, &evidence, &mut change);
    ui.add_space(14.0);

    egui::ScrollArea::vertical()
        .id_salt("task-detail")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            widgets::section(ui, "WHAT DONE LOOKS LIKE");
            ui.add_space(2.0);
            let intent = if task.intent.is_empty() {
                "No description."
            } else {
                &task.intent
            };
            widgets::paragraph(ui, intent, p.text);
            ui.add_space(16.0);

            if let Some(plan) = plan(ui, studio, d, task) {
                change = Some(plan);
            }
            ui.add_space(16.0);

            if task.state == TaskState::Review
                || evidence.has_any(task)
                || task.approved_by().is_some()
            {
                evidence::show(ui, studio, &mut d.review, task, &evidence);
                ui.add_space(16.0);
            }
            let decisions =
                evidence::review_files(ui, studio, &mut d.review, task, &evidence.reviewable);
            if !decisions.is_empty() {
                change = Some(evidence::decide(decisions));
            }

            widgets::section(ui, "NOTE");
            ui.add_space(2.0);
            widgets::text_box(ui, &mut d.note, "A note for whoever picks this up", 2);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let ready = !d.note.trim().is_empty();
                ui.add_enabled_ui(ready, |ui| {
                    if widgets::button(ui, Tone::Secondary, None, "Add note").clicked() {
                        change = Some(TaskChange {
                            note: Some(std::mem::take(&mut d.note)),
                            ..TaskChange::default()
                        });
                    }
                });
            });
            ui.add_space(18.0);

            widgets::section(ui, "HISTORY");
            ui.add_space(6.0);
            history(ui, studio, task);
        });
    d.evidence = Some(evidence);
    change
}

/// The title, which a click turns into a field, and the close button. True when closed.
fn header(
    ui: &mut Ui,
    studio: &Studio,
    d: &mut Detail,
    task: &Task,
    change: &mut Option<TaskChange>,
) -> bool {
    let p = studio.palette;
    let mut close = false;
    let subtitle = format!(
        "#{} · filed by {} {}",
        task.id,
        harness_name(&task.created_by),
        widgets::ago(task.created_ms)
    );
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_max_width(ui.available_width() - 40.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            let font = theme::strong(size::HEADING + 2.0);
            match d.renaming.as_mut() {
                Some(title) => {
                    let edit = ui.add(
                        egui::TextEdit::multiline(title)
                            .id(egui::Id::new(("rename", task.id)))
                            .font(font)
                            .desired_rows(1)
                            .desired_width(f32::INFINITY)
                            .return_key(None),
                    );
                    if !edit.has_focus() && !edit.lost_focus() {
                        edit.request_focus();
                    }
                    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (edit.has_focus() && enter) || edit.lost_focus() {
                        let title = d.renaming.take().unwrap_or_default();
                        let title = title.trim().replace('\n', " ");
                        if !title.is_empty() && title != task.title {
                            *change = Some(TaskChange {
                                title: Some(title),
                                ..TaskChange::default()
                            });
                        }
                    }
                    widgets::text(ui, "Enter to save, Esc to cancel", size::TINY, p.text3);
                }
                None => {
                    let label = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new(&task.title).font(font).color(p.text),
                            )
                            .wrap()
                            .sense(Sense::click()),
                        )
                        .on_hover_cursor(egui::CursorIcon::Text)
                        .on_hover_text("Click to rename");
                    if label.hovered() {
                        ui.painter().hline(
                            label.rect.x_range(),
                            label.rect.bottom() + 1.0,
                            Stroke::new(1.0, p.border_strong),
                        );
                    }
                    if label.clicked() {
                        d.renaming = Some(task.title.clone());
                    }
                    widgets::text(ui, &subtitle, size::SMALL, p.text3);
                }
            }
        });
        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
            close = widgets::icon_button(ui, Icon::Close, "Close (Esc)").clicked();
        });
    });
    ui.add_space(10.0);
    close
}

/// The buttons for what to do next, by state.
fn actions(
    ui: &mut Ui,
    studio: &mut Studio,
    d: &mut Detail,
    task: &Task,
    evidence: &Evidence,
    change: &mut Option<TaskChange>,
) {
    let p = studio.palette;
    match task.state {
        TaskState::Review => {
            let (_, rejected) = tally(task, &evidence.reviewable);
            if d.confirm_approve {
                confirm_approve(ui, studio, d, evidence, change);
                return;
            }
            ui.horizontal_wrapped(|ui| {
                if !rejected.is_empty() {
                    let label = format!(
                        "Send back the {} rejected {}",
                        rejected.len(),
                        if rejected.len() == 1 { "file" } else { "files" }
                    );
                    if widgets::button(ui, Tone::Primary, Some(Icon::Refresh), &label)
                        .on_hover_text(
                            "Moves the task to To do with a note naming each rejected file",
                        )
                        .clicked()
                    {
                        *change = Some(TaskChange {
                            state: Some(TaskState::Todo),
                            note: Some(send_back_note(
                                task,
                                &rejected,
                                &std::mem::take(&mut d.note),
                            )),
                            ..TaskChange::default()
                        });
                    }
                }
                let tone = if rejected.is_empty() {
                    Tone::Primary
                } else {
                    Tone::Secondary
                };
                match &evidence.standing.refused {
                    Some(why) => {
                        ui.add_enabled_ui(false, |ui| {
                            widgets::button(ui, tone, Some(Icon::Check), "Approve")
                                .on_disabled_hover_text(why);
                        });
                    }
                    None => {
                        if widgets::button(ui, tone, Some(Icon::Check), "Approve")
                            .on_hover_text("Marks it done. Done is the record that it merged.")
                            .clicked()
                        {
                            d.confirm_approve = true;
                        }
                    }
                }
                if widgets::button(ui, Tone::Secondary, None, "Request changes")
                    .on_hover_text("Moves the task back to To do with your note")
                    .clicked()
                {
                    *change = Some(TaskChange {
                        state: Some(TaskState::Todo),
                        note: Some(take_note(&mut d.note, "Changes requested.")),
                        ..TaskChange::default()
                    });
                }
            });
        }
        TaskState::Todo | TaskState::InProgress => {
            hand_off(ui, studio, d, task);
            ui.horizontal_wrapped(|ui| {
                if widgets::button(ui, Tone::Ghost, None, "Cancel task").clicked() {
                    *change = Some(TaskChange {
                        state: Some(TaskState::Cancelled),
                        note: Some(take_note(&mut d.note, "Cancelled in the studio.")),
                        ..TaskChange::default()
                    });
                }
            });
        }
        TaskState::Done | TaskState::Cancelled => {
            ui.horizontal_wrapped(|ui| {
                if widgets::button(ui, Tone::Secondary, Some(Icon::Refresh), "Reopen").clicked() {
                    *change = Some(TaskChange {
                        state: Some(TaskState::Todo),
                        note: Some(take_note(&mut d.note, "Reopened in the studio.")),
                        ..TaskChange::default()
                    });
                }
                if task.state == TaskState::Done && evidence.goldens[0] > 0 {
                    let waiting = evidence.goldens[0];
                    if widgets::button(
                        ui,
                        Tone::Primary,
                        Some(Icon::Image),
                        &format!(
                            "Approve {waiting} {}",
                            if waiting == 1 { "golden" } else { "goldens" }
                        ),
                    )
                    .on_hover_text("The task is done, so its proposed goldens can be approved")
                    .clicked()
                    {
                        studio.run(Command::OpenGoldens(Some(task.id)));
                    }
                }
                if let Some(by) = task.approved_by() {
                    widgets::text(
                        ui,
                        &format!("Approved by {}", harness_name(by)),
                        size::SMALL,
                        p.text3,
                    );
                }
            });
        }
    }
}

/// "Approve as <name>?", since Done is the record that the work merged, and what else it
/// approves: the assets in its batch, and the goldens it lets a person approve.
fn confirm_approve(
    ui: &mut Ui,
    studio: &Studio,
    d: &mut Detail,
    evidence: &Evidence,
    change: &mut Option<TaskChange>,
) {
    let p = studio.palette;
    egui::Frame::new()
        .fill(p.accent_soft)
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            widgets::strong(
                ui,
                &format!("Approve as {}?", studio.person()),
                size::BODY,
            );
            let hint = if studio.project.person.trim().is_empty() {
                "Done is the record that it merged. Add your name in Settings so approvals carry it."
            } else {
                "Done is the record that it merged, under your name."
            };
            widgets::text(ui, hint, size::SMALL, p.text2);
            if let Some(count) = d.review.batch.count().filter(|count| *count > 0) {
                widgets::text(
                    ui,
                    &format!(
                        "It also approves the {count} generated or third-party {} in its batch.",
                        if count == 1 { "file" } else { "files" }
                    ),
                    size::SMALL,
                    p.text2,
                );
            }
            if evidence.goldens[0] > 0 {
                widgets::text(
                    ui,
                    &format!(
                        "Then its {} proposed {} can be approved on Goldens.",
                        evidence.goldens[0],
                        if evidence.goldens[0] == 1 { "golden" } else { "goldens" }
                    ),
                    size::SMALL,
                    p.text2,
                );
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if widgets::button(ui, Tone::Primary, Some(Icon::Check), "Approve").clicked() {
                    d.confirm_approve = false;
                    *change = Some(TaskChange {
                        state: Some(TaskState::Done),
                        note: Some(take_note(&mut d.note, "Approved in the studio.")),
                        ..TaskChange::default()
                    });
                }
                if widgets::button(ui, Tone::Ghost, None, "Cancel").clicked() {
                    d.confirm_approve = false;
                }
            });
        });
}

/// Run and Copy command, with the harness to copy for. When an agent already holds the task,
/// one click says so and a second goes ahead.
fn hand_off(ui: &mut Ui, studio: &mut Studio, d: &mut Detail, task: &Task) {
    let p = studio.palette;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64);
    let held = holder(task, now);
    if let (Some(name), false) = (&held, d.confirm_take) {
        ui.horizontal_wrapped(|ui| {
            if widgets::button(ui, Tone::Secondary, Some(Icon::Agents), &format!("Already with {name}"))
                .on_hover_text(format!(
                    "{name} is working on this task. Click to run or copy a command for another agent anyway."
                ))
                .clicked()
            {
                d.confirm_take = true;
            }
        });
        ui.add_space(4.0);
        return;
    }
    let anyway = if held.is_some() { " anyway" } else { "" };
    let order = harness_order(&studio.project.harnesses);
    let picked: &'static Harness = d
        .harness
        .and_then(Harness::find)
        .or_else(|| order.first().map(|status| status.harness))
        .unwrap_or(&HARNESSES[0]);
    let ready = studio
        .project
        .harnesses
        .iter()
        .find(|status| status.harness.id == picked.id)
        .is_some_and(HarnessStatus::ready_to_launch);
    let runner = if ready {
        Some(picked)
    } else {
        studio.project.runner()
    };
    let prompt = task_prompt(task.id);
    let command = picked.start_command(&prompt);
    ui.horizontal_wrapped(|ui| {
        match runner {
            Some(harness) => {
                if widgets::button(ui, Tone::Primary, Some(Icon::Play), &format!("Run{anyway}"))
                    .on_hover_text(format!(
                        "Opens a terminal at the project with {} working on this task.",
                        harness.name
                    ))
                    .clicked()
                {
                    studio.run(Command::Launch(harness, Some(task.id)));
                    d.confirm_take = false;
                }
            }
            None => shell::soon(ui, Tone::Primary, Some(Icon::Play), "Run", NO_RUNNER),
        }
        let (label, text, what) = match &command {
            Some(command) => (
                format!("Copy command{anyway}"),
                command.clone(),
                "the command",
            ),
            None => (format!("Copy prompt{anyway}"), prompt.clone(), "the prompt"),
        };
        let hover = match &command {
            Some(command) => format!("{command}\nRun it in a terminal at the project root."),
            None => format!(
                "{} has no command line. Paste this into its chat: {prompt}",
                picked.name
            ),
        };
        if widgets::button(ui, Tone::Secondary, Some(Icon::Terminal), &label)
            .on_hover_text(hover)
            .clicked()
        {
            studio.run(Command::Copy(text, what));
            d.confirm_take = false;
        }
        let mut choice = picked.id;
        egui::ComboBox::from_id_salt("copy-harness")
            .selected_text(egui::RichText::new(picked.name).font(theme::body(size::SMALL + 0.5)))
            .width(120.0)
            .truncate()
            .show_ui(ui, |ui| {
                for status in &order {
                    let note = match (status.installed.is_some(), status.configured) {
                        (true, true) => "",
                        (true, false) => " · not set up",
                        (false, true) => " · not installed",
                        (false, false) => " · not set up",
                    };
                    ui.selectable_value(
                        &mut choice,
                        status.harness.id,
                        format!("{}{note}", status.harness.name),
                    );
                }
            })
            .response
            .on_hover_text("The agent Copy command starts");
        if choice != picked.id {
            d.harness = Some(choice);
        }
    });
    if held.is_some() {
        widgets::text(
            ui,
            "Another agent holds this task. Two agents on one task undo each other's work.",
            size::SMALL,
            p.review,
        );
    }
    ui.add_space(4.0);
}

/// The plan: where the task sits and who decides it. A click on Edit turns it into fields.
fn plan(ui: &mut Ui, studio: &mut Studio, d: &mut Detail, task: &Task) -> Option<TaskChange> {
    let p = studio.palette;
    let mut change = None;
    ui.horizontal(|ui| {
        widgets::section(ui, "PLAN");
        if d.plan.is_none() {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::button(ui, Tone::Ghost, None, "Edit")
                    .on_hover_text("Set the milestone, area, priority, who approves and links")
                    .clicked()
                {
                    d.plan = Some(PlanDraft::of(task));
                    d.plan_error = None;
                }
            });
        }
    });
    ui.add_space(2.0);
    if let Some(draft) = d.plan.as_mut() {
        let games = studio.project.games.clone();
        let mut save = false;
        let mut cancel = false;
        plan_fields(ui, draft, &games, task.id);
        if let Some(error) = &d.plan_error {
            widgets::text(ui, error, size::SMALL, p.danger);
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            save = widgets::button(ui, Tone::Primary, None, "Save plan").clicked();
            cancel = widgets::button(ui, Tone::Ghost, None, "Cancel").clicked();
        });
        if save {
            match draft.changes(task) {
                Ok(map) if map.is_empty() => d.plan = None,
                Ok(map) => {
                    change = Some(TaskChange {
                        meta: Some(map),
                        ..TaskChange::default()
                    });
                    d.plan = None;
                    d.plan_error = None;
                }
                Err(error) => d.plan_error = Some(error),
            }
        }
        if cancel {
            d.plan = None;
            d.plan_error = None;
        }
        return change;
    }

    let meta = &task.meta;
    let mut empty = true;
    let mut fact = |ui: &mut Ui, key: &str, value: &str| {
        if !value.is_empty() {
            widgets::fact(ui, key, value);
            empty = false;
        }
    };
    fact(ui, "Game", &meta.game);
    fact(ui, "Milestone", &meta.milestone);
    fact(ui, "Area", &meta.area);
    fact(ui, "Chapter", &meta.chapter);
    if meta.priority != Priority::Normal {
        fact(ui, "Priority", meta.priority.label());
    }
    if meta.risk != Risk::Autonomous {
        fact(ui, "Risk", meta.risk.label());
    }
    fact(ui, "Assignee", &harness_name(&meta.assignee));
    fact(ui, "Approvers", &meta.approvers.join(", "));
    fact(ui, "Labels", &meta.labels.join(", "));
    fact(ui, "Origin", &meta.origin);
    if !meta.depends_on.is_empty() {
        empty = false;
        link_list(ui, "Depends on", |ui| {
            for id in &meta.depends_on {
                let other = studio.project.task(*id);
                let (text, color) = match other {
                    Some(other) => (format!("#{id} {}", other.title), p.state(other.state)),
                    None => (format!("#{id} is not on the board"), p.text3),
                };
                if link(ui, &text, color, other.is_some()).clicked() {
                    select(studio, Some(*id));
                }
            }
        });
    }
    if !meta.spec_refs.is_empty() {
        empty = false;
        link_list(ui, "Specs", |ui| {
            for reference in &meta.spec_refs {
                let module = module_of(studio, reference);
                let response = link(ui, reference, p.text3, module.is_some());
                match module {
                    Some(name) => {
                        if response
                            .on_hover_text("Open the module on Engine")
                            .clicked()
                        {
                            studio.run(Command::OpenModule(name));
                        }
                    }
                    None => {
                        response.on_hover_text("Not a module spec in this project");
                    }
                }
            }
        });
    }
    if empty {
        widgets::text(
            ui,
            "Nothing planned yet. Edit to set a milestone, area, priority or who approves.",
            size::SMALL,
            p.text3,
        );
    }
    change
}

/// The module a spec reference names, such as `docs/game-engine/modules/core/kernel.md#ticks`.
fn module_of(studio: &Studio, reference: &str) -> Option<String> {
    let path = reference.split('#').next().unwrap_or(reference).trim();
    let stem = path
        .rsplit('/')
        .next()
        .unwrap_or(path)
        .trim_end_matches(".md");
    studio
        .project
        .modules
        .iter()
        .find(|spec| {
            spec.path.to_string_lossy().replace('\\', "/") == path
                || (!path.contains('/') && spec.name == stem)
        })
        .map(|spec| spec.name.clone())
}

fn link_list(ui: &mut Ui, key: &str, rows: impl FnOnce(&mut Ui)) {
    let p = theme::palette(ui.ctx());
    ui.horizontal(|ui| {
        ui.set_min_height(22.0);
        ui.vertical(|ui| {
            ui.add_space(1.0);
            widgets::cell(ui, key, 96.0, theme::body(size::SMALL), p.text3);
        });
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            rows(ui);
        });
    });
}

/// A line of text that reads as a link when `live`.
fn link(ui: &mut Ui, text: &str, dot: egui::Color32, live: bool) -> egui::Response {
    let p = theme::palette(ui.ctx());
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(
        vec2(width, 20.0),
        if live { Sense::click() } else { Sense::hover() },
    );
    ui.painter()
        .circle_filled(pos2(rect.left() + 4.0, rect.center().y), 3.0, dot);
    let hovered = live && response.hovered();
    widgets::paint_truncated_centered(
        ui.painter(),
        pos2(rect.left() + 14.0, rect.center().y),
        text,
        theme::body(size::SMALL + 0.5),
        if hovered {
            p.accent
        } else if live {
            p.text
        } else {
            p.text3
        },
        width - 14.0,
    );
    if live {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// A labelled row of the plan form.
fn plan_row(ui: &mut Ui, key: &str, add: impl FnOnce(&mut Ui)) {
    let p = theme::palette(ui.ctx());
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        widgets::cell(ui, key, 96.0, theme::body(size::SMALL), p.text3);
        add(ui);
    });
}

fn plan_text(ui: &mut Ui, key: &str, value: &mut String, hint: &str) {
    plan_row(ui, key, |ui| {
        ui.add(
            egui::TextEdit::singleline(value)
                .hint_text(hint)
                .desired_width(f32::INFINITY),
        );
    });
}

fn plan_fields(ui: &mut Ui, draft: &mut PlanDraft, games: &[String], id: u64) {
    plan_row(ui, "Game", |ui| {
        let shown = if draft.game.is_empty() {
            "None".to_string()
        } else {
            draft.game.clone()
        };
        egui::ComboBox::from_id_salt(("plan-game", id))
            .selected_text(shown)
            .width(ui.available_width().min(200.0))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut draft.game, String::new(), "None");
                for game in games {
                    ui.selectable_value(&mut draft.game, game.clone(), game);
                }
            });
    });
    plan_text(ui, "Milestone", &mut draft.milestone, "P1 M2");
    plan_text(ui, "Area", &mut draft.area, "A region, district or level");
    plan_text(ui, "Chapter", &mut draft.chapter, "A chapter or mission");
    plan_row(ui, "Priority", |ui| {
        egui::ComboBox::from_id_salt(("plan-priority", id))
            .selected_text(draft.priority.label())
            .width(140.0)
            .show_ui(ui, |ui| {
                for priority in Priority::ALL {
                    ui.selectable_value(&mut draft.priority, priority, priority.label());
                }
            });
    });
    plan_row(ui, "Risk", |ui| {
        egui::ComboBox::from_id_salt(("plan-risk", id))
            .selected_text(draft.risk.label())
            .width(180.0)
            .show_ui(ui, |ui| {
                for risk in Risk::ALL {
                    ui.selectable_value(&mut draft.risk, risk, risk.label());
                }
            });
    });
    plan_text(
        ui,
        "Assignee",
        &mut draft.assignee,
        "A person, or a harness such as claude-code",
    );
    plan_text(
        ui,
        "Approvers",
        &mut draft.approvers,
        "Roles or names, comma separated",
    );
    plan_text(ui, "Labels", &mut draft.labels, "Comma separated");
    plan_text(ui, "Depends on", &mut draft.depends_on, "#12, #40");
    let p = theme::palette(ui.ctx());
    if ids(&draft.depends_on).is_err() {
        widgets::text(
            ui,
            "Write task numbers like #12, #40.",
            size::TINY,
            p.danger,
        );
    }
    plan_row(ui, "Specs", |ui| {
        ui.add(
            egui::TextEdit::multiline(&mut draft.spec_refs)
                .hint_text("docs/game-engine/modules/core/kernel.md#ticks, one per line")
                .desired_rows(2)
                .desired_width(f32::INFINITY),
        );
    });
}

fn take_note(note: &mut String, fallback: &str) -> String {
    let text = std::mem::take(note);
    if text.trim().is_empty() {
        fallback.to_string()
    } else {
        text
    }
}

fn history(ui: &mut Ui, studio: &Studio, task: &Task) {
    let p = studio.palette;
    let mut entries: Vec<(u64, String, Option<TaskState>, String)> = vec![(
        task.created_ms,
        task.created_by.clone(),
        Some(TaskState::Todo),
        String::new(),
    )];
    entries.extend(task.notes.iter().map(|note| {
        (
            note.at_ms,
            note.author.clone(),
            note.state,
            note.text.clone(),
        )
    }));
    let count = entries.len();
    let x = ui.max_rect().left() + 7.0;
    let mut dots = Vec::with_capacity(count);
    for (index, (at, author, state, text)) in entries.into_iter().rev().enumerate() {
        let mut dot = ui.cursor().top() + 9.0;
        ui.horizontal(|ui| {
            ui.add_space(22.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                let what = match (index + 1 == count, state) {
                    (true, _) => "filed it".to_string(),
                    (false, Some(TaskState::Done)) => "approved it".to_string(),
                    (false, Some(state)) => format!("moved it to {}", state.label()),
                    (false, None) => "added a note".to_string(),
                };
                // The time first, so it keeps one line and the words wrap beside it.
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let time = ui.add(
                            egui::Label::new(
                                egui::RichText::new(widgets::ago(at))
                                    .font(theme::body(size::SMALL))
                                    .color(p.text3),
                            )
                            .wrap_mode(egui::TextWrapMode::Extend),
                        );
                        dot = time.rect.center().y;
                        ui.add_space(8.0);
                        let words = Layout::left_to_right(Align::Center).with_main_wrap(true);
                        ui.with_layout(words, |ui| {
                            widgets::strong(ui, &harness_name(&author), size::SMALL + 0.5);
                            widgets::text(ui, &what, size::SMALL + 0.5, p.text2);
                        });
                    });
                });
                if !text.is_empty() {
                    widgets::paragraph(ui, &text, p.text);
                }
            });
        });
        dots.push((dot, state.map_or(p.text3, |state| p.state(state))));
        ui.add_space(10.0);
    }
    // A line joins each dot to the next; the dots sit level with their first line.
    for pair in dots.windows(2) {
        ui.painter().vline(
            x,
            (pair[0].0 + 8.0)..=(pair[1].0 - 8.0),
            Stroke::new(1.0, p.border_strong),
        );
    }
    for (y, color) in dots {
        ui.painter().circle_filled(pos2(x, y), 4.0, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mer_agents::{TaskMeta, TaskRun};

    #[test]
    fn a_recent_run_or_a_harness_assignee_holds_the_task() {
        let mut task = Task {
            id: 1,
            title: "t".into(),
            intent: String::new(),
            kind: TaskKind::Feature,
            state: TaskState::InProgress,
            created_by: "studio".into(),
            created_ms: 0,
            updated_ms: 0,
            meta: TaskMeta::default(),
            checks: Vec::new(),
            decisions: Vec::new(),
            runs: Vec::new(),
            notes: Vec::new(),
        };
        let now = 10 * RUN_HOLDS_MS;
        assert_eq!(holder(&task, now), None);
        task.runs.push(TaskRun {
            harness: "codex".into(),
            started_ms: now - 60_000,
            ..TaskRun::default()
        });
        assert_eq!(holder(&task, now).as_deref(), Some("Codex CLI"));
        task.runs[0].started_ms = 0;
        assert_eq!(holder(&task, now), None, "an old run has let go");
        task.meta.assignee = "claude-code".into();
        assert_eq!(holder(&task, now).as_deref(), Some("Claude Code"));
        task.state = TaskState::Todo;
        assert_eq!(holder(&task, now), None);
    }
}
