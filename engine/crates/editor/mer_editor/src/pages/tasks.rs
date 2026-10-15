//! Tasks: the board people and agents share, one lane per state.

use egui::{
    pos2, vec2, Align, Frame, Layout, Margin, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder,
};
use mer_agents::{task_prompt, Task, TaskChange, TaskState, HARNESSES};

use crate::icons::Icon;
use crate::pages::home::kind_label;
use crate::pages::NO_RUNNER;
use crate::shell::{self, harness_name, matches};
use crate::studio::{Command, Studio};
use crate::theme::{self, radius, size};
use crate::widgets::{self, Tone};

#[derive(Default)]
pub struct State {
    pub selected: Option<u64>,
    pub filter: String,
    pub show_cancelled: bool,
    pub note: String,
}

const LANES: [TaskState; 4] = [
    TaskState::Todo,
    TaskState::InProgress,
    TaskState::Review,
    TaskState::Done,
];

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let open = studio
        .project
        .tasks
        .iter()
        .filter(|task| task.state.is_open())
        .count();
    let cancelled = studio
        .project
        .tasks
        .iter()
        .filter(|task| task.state == TaskState::Cancelled)
        .count();
    shell::header(
        ui,
        "Tasks",
        &format!("The board people and agents share. {open} open."),
        |ui| {
            if widgets::button(ui, Tone::Primary, Some(Icon::Plus), "New task").clicked() {
                studio.run(Command::NewTask);
            }
            widgets::search_field(ui, &mut studio.tasks.filter, "Filter tasks", 220.0);
            if cancelled > 0
                && widgets::chip(
                    ui,
                    &format!("Cancelled {cancelled}"),
                    studio.tasks.show_cancelled,
                )
                .clicked()
            {
                studio.tasks.show_cancelled = !studio.tasks.show_cancelled;
            }
        },
    );

    if studio.project.tasks.is_empty() {
        widgets::empty_state(
            ui,
            Icon::Tasks,
            "No tasks yet",
            "Describe what you want on Home, or ask an agent to file tasks with tasks_create. Each task is a file in .eucalyptus/tasks/.",
        );
        return;
    }

    let body = ui.available_rect_before_wrap().shrink2(vec2(20.0, 0.0));
    let body = Rect::from_min_max(body.min, body.max - vec2(0.0, 16.0));
    let gap = 12.0;
    let lane_width = ((body.width() - gap * 3.0) / 4.0).max(180.0);
    for (index, state) in LANES.into_iter().enumerate() {
        let rect = Rect::from_min_size(
            pos2(body.left() + index as f32 * (lane_width + gap), body.top()),
            vec2(lane_width, body.height()),
        );
        lane(ui, studio, state, rect);
    }
    ui.allocate_rect(body, Sense::hover());
}

fn lane(ui: &mut Ui, studio: &mut Studio, state: TaskState, rect: Rect) {
    let p = studio.palette;
    ui.painter().rect_filled(rect, radius::CARD, p.hover);
    let filter = studio.tasks.filter.clone();
    let mut tasks: Vec<&Task> = studio
        .project
        .tasks
        .iter()
        .filter(|task| {
            task.state == state
                || state == TaskState::Done
                    && studio.tasks.show_cancelled
                    && task.state == TaskState::Cancelled
        })
        .filter(|task| {
            matches(
                &format!("#{} {} {}", task.id, task.title, task.intent),
                &filter,
            )
        })
        .collect();
    tasks.sort_by_key(|task| std::cmp::Reverse(task.updated_ms));

    let mut child = ui.new_child(UiBuilder::new().max_rect(rect.shrink(10.0)));
    child.horizontal(|ui| {
        let (dot, _) = ui.allocate_exact_size(vec2(10.0, 20.0), Sense::hover());
        ui.painter()
            .circle_filled(dot.center(), 4.0, p.state(state));
        widgets::strong(ui, state.label(), size::BODY);
        widgets::text(ui, &tasks.len().to_string(), size::SMALL, p.text3);
    });
    child.add_space(4.0);
    let mut clicked = None;
    egui::ScrollArea::vertical()
        .id_salt(state.as_str())
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            for task in &tasks {
                if card(ui, studio, task) {
                    clicked = Some(task.id);
                }
            }
            if tasks.is_empty() {
                ui.add_space(8.0);
                ui.vertical_centered(|ui| {
                    widgets::text(ui, "Nothing here", size::SMALL, p.text3);
                });
            }
        });
    if let Some(id) = clicked {
        studio.tasks.selected = if studio.tasks.selected == Some(id) {
            None
        } else {
            Some(id)
        };
        studio.tasks.note.clear();
    }
}

fn card(ui: &mut Ui, studio: &Studio, task: &Task) -> bool {
    let p = studio.palette;
    let selected = studio.tasks.selected == Some(task.id);
    let width = ui.available_width();
    let response = Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, if selected { p.accent } else { p.border }))
        .corner_radius(10)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(width - 24.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                widgets::text(ui, &format!("#{}", task.id), size::SMALL, p.text3);
                widgets::text(ui, &kind_label(task.kind), size::SMALL, p.text3);
                if task.state == TaskState::Cancelled {
                    widgets::text(ui, "Cancelled", size::SMALL, p.danger);
                }
            });
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&task.title)
                        .font(theme::strong(size::BODY - 0.5))
                        .color(p.text),
                )
                .wrap()
                .selectable(false),
            );
            let who = task
                .notes
                .last()
                .map_or(task.created_by.as_str(), |note| note.author.as_str());
            let (who, when) = (harness_name(who), widgets::ago(task.updated_ms));
            widgets::meta(ui, &[who.as_str(), when.as_str()], p.text3);
        })
        .response;
    let response = ui
        .interact(
            response.rect,
            ui.id().with(("task", task.id)),
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.hovered() && !selected {
        ui.painter().rect_stroke(
            response.rect,
            10,
            Stroke::new(1.0, p.border_strong),
            StrokeKind::Inside,
        );
    }
    response.clicked()
}

pub fn detail(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let Some(task) = studio
        .tasks
        .selected
        .and_then(|id| studio.project.task(id))
        .cloned()
    else {
        return;
    };
    let subtitle = format!(
        "#{} · {} · filed by {} {}",
        task.id,
        kind_label(task.kind),
        harness_name(&task.created_by),
        widgets::ago(task.created_ms)
    );
    if crate::pages::detail_header(ui, &task.title, &subtitle) {
        studio.tasks.selected = None;
        return;
    }
    widgets::pill(ui, task.state.label(), p.state(task.state));
    ui.add_space(10.0);

    let mut change: Option<TaskChange> = None;
    let runner = studio.project.runner();
    let command = runner
        .unwrap_or(&HARNESSES[0])
        .start_command(&task_prompt(task.id))
        .unwrap_or_else(|| task_prompt(task.id));
    ui.horizontal_wrapped(|ui| match task.state {
        TaskState::Review => {
            if widgets::button(ui, Tone::Primary, Some(Icon::Check), "Approve").clicked() {
                change = Some(TaskChange {
                    state: Some(TaskState::Done),
                    note: Some(take_note(&mut studio.tasks.note, "Approved in the studio.")),
                    ..TaskChange::default()
                });
            }
            if widgets::button(ui, Tone::Secondary, None, "Request changes")
                .on_hover_text("Moves the task back to To do with your note")
                .clicked()
            {
                change = Some(TaskChange {
                    state: Some(TaskState::Todo),
                    note: Some(take_note(&mut studio.tasks.note, "Changes requested.")),
                    ..TaskChange::default()
                });
            }
        }
        TaskState::Todo | TaskState::InProgress => {
            match runner {
                Some(harness) => {
                    if widgets::button(ui, Tone::Primary, Some(Icon::Play), "Run")
                        .on_hover_text(format!(
                            "Opens a terminal at the project with {} working on this task.",
                            harness.name
                        ))
                        .clicked()
                    {
                        studio.run(Command::Launch(harness, Some(task.id)));
                    }
                }
                None => shell::soon(ui, Tone::Primary, Some(Icon::Play), "Run", NO_RUNNER),
            }
            if widgets::button(ui, Tone::Secondary, Some(Icon::Terminal), "Copy command")
                .on_hover_text(format!(
                    "{command}\nRun it in a terminal at the project root."
                ))
                .clicked()
            {
                studio.run(Command::Copy(command.clone(), "the command"));
            }
            if widgets::button(ui, Tone::Ghost, None, "Cancel task").clicked() {
                change = Some(TaskChange {
                    state: Some(TaskState::Cancelled),
                    note: Some(take_note(
                        &mut studio.tasks.note,
                        "Cancelled in the studio.",
                    )),
                    ..TaskChange::default()
                });
            }
        }
        TaskState::Done | TaskState::Cancelled => {
            if widgets::button(ui, Tone::Secondary, Some(Icon::Refresh), "Reopen").clicked() {
                change = Some(TaskChange {
                    state: Some(TaskState::Todo),
                    note: Some(take_note(&mut studio.tasks.note, "Reopened in the studio.")),
                    ..TaskChange::default()
                });
            }
        }
    });
    ui.add_space(14.0);

    egui::ScrollArea::vertical()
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

            widgets::section(ui, "NOTE");
            ui.add_space(2.0);
            widgets::text_box(
                ui,
                &mut studio.tasks.note,
                "A note for whoever picks this up",
                2,
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let ready = !studio.tasks.note.trim().is_empty();
                ui.add_enabled_ui(ready, |ui| {
                    if widgets::button(ui, Tone::Secondary, None, "Add note").clicked() {
                        change = Some(TaskChange {
                            note: Some(std::mem::take(&mut studio.tasks.note)),
                            ..TaskChange::default()
                        });
                    }
                });
            });
            ui.add_space(18.0);

            widgets::section(ui, "HISTORY");
            ui.add_space(6.0);
            history(ui, studio, &task);
        });

    if let Some(change) = change {
        if let Err(err) = studio.project.update_task(task.id, change) {
            studio.toast(format!("Could not update the task: {err}"));
        }
    }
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
