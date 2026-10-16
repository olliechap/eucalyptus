//! Home: say what to build, see what needs you, and see what agents are doing.

use egui::{
    vec2, Align, Frame, Key, KeyboardShortcut, Layout, Margin, Modifiers, Rect, Sense, Stroke, Ui,
    Vec2,
};
use mer_agent_surface::Outcome;
use mer_agents::{task_prompt, Harness, TaskKind, TaskState};

use crate::icons::{self, Icon};
use crate::shell::harness_name;
use crate::studio::{Command, Page, Studio};
use crate::theme::{self, size};
use crate::widgets::{self, Tone};

#[derive(Default)]
pub struct State {
    pub draft: String,
    pub kind: TaskKind,
    /// Put the cursor in the composer on the next frame.
    pub focus: bool,
    /// The task this page just filed, to offer next steps.
    pub filed: Option<u64>,
}

/// `spec_change` reads as "Spec change".
pub fn kind_label(kind: TaskKind) -> String {
    let words = kind.as_str().replace('_', " ");
    let mut chars = words.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// The first line, cut to a title.
pub fn title_of(text: &str) -> String {
    let line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim();
    if line.chars().count() <= 80 {
        return line.to_string();
    }
    let cut: String = line.chars().take(77).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
    format!("{cut}...")
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let width = (ui.available_width() - 64.0).clamp(320.0, 820.0);
            let left = (ui.available_width() - width) / 2.0;
            ui.horizontal(|ui| {
                ui.add_space(left);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.add_space((ui.ctx().content_rect().height() * 0.09).clamp(28.0, 96.0));
                    hero(ui, studio);
                    ui.add_space(28.0);
                    overview(ui, studio);
                    ui.add_space(28.0);
                    review(ui, studio);
                    activity(ui, studio);
                    ui.add_space(40.0);
                });
            });
        });
}

fn hero(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    ui.vertical_centered(|ui| {
        let (tile, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
        ui.painter().rect_filled(tile, 14, p.accent_soft);
        icons::paint(
            ui.painter(),
            Rect::from_center_size(tile.center(), Vec2::splat(30.0)),
            Icon::Leaf,
            p.accent,
        );
        ui.add_space(14.0);
        widgets::strong(ui, "What should we build next?", size::DISPLAY);
        ui.add_space(4.0);
        widgets::text(
            ui,
            "Describe it here and it goes on the board. An agent builds it, and you review the result.",
            size::BODY,
            p.text2,
        );
    });
    ui.add_space(22.0);

    let state = &mut studio.home;
    let mut submit = false;
    let focused = ui.memory(|memory| memory.has_focus(egui::Id::new("composer")));
    Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(
            1.0,
            if focused {
                p.accent.gamma_multiply(0.7)
            } else {
                p.border_strong
            },
        ))
        .corner_radius(16)
        .shadow(egui::Shadow {
            offset: [0, 6],
            blur: 24,
            spread: 0,
            color: p.shadow.gamma_multiply(0.5),
        })
        .inner_margin(Margin {
            left: 16,
            right: 12,
            top: 14,
            bottom: 10,
        })
        .show(ui, |ui| {
            let edit = ui.add(
                egui::TextEdit::multiline(&mut state.draft)
                    .id(egui::Id::new("composer"))
                    .hint_text(
                        egui::RichText::new("Describe a feature, a fix, or content to make...")
                            .color(p.text3),
                    )
                    .frame(Frame::NONE)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .font(theme::body(size::BODY + 1.0))
                    .return_key(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter)),
            );
            if std::mem::take(&mut state.focus) {
                edit.request_focus();
                edit.scroll_to_me(Some(Align::Center));
            }
            if edit.has_focus() && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift) {
                submit = true;
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("task-kind")
                    .selected_text(
                        egui::RichText::new(kind_label(state.kind))
                            .font(theme::body(size::SMALL + 0.5)),
                    )
                    .width(118.0)
                    .show_ui(ui, |ui| {
                        for kind in TaskKind::ALL {
                            ui.selectable_value(&mut state.kind, kind, kind_label(kind));
                        }
                    })
                    .response
                    .on_hover_text("What kind of work this is");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let ready = !state.draft.trim().is_empty();
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
                    let fill = if ready { p.accent } else { p.selected };
                    ui.painter().circle_filled(rect.center(), 17.0, fill);
                    icons::paint(
                        ui.painter(),
                        Rect::from_center_size(rect.center(), Vec2::splat(18.0)),
                        Icon::Send,
                        if ready { p.on_accent } else { p.text3 },
                    );
                    if response
                        .on_hover_text("Add to the board (Enter)")
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        submit = true;
                    }
                    ui.add_space(4.0);
                    widgets::text(ui, "Shift Enter for a new line", size::TINY, p.text3);
                });
            });
        });

    if submit && !studio.home.draft.trim().is_empty() {
        let draft = std::mem::take(&mut studio.home.draft);
        let kind = studio.home.kind;
        match studio
            .project
            .create_task(&title_of(&draft), draft.trim(), kind)
        {
            Ok(id) => {
                studio.home.filed = Some(id);
                studio.toast(format!("Task #{id} is on the board"));
            }
            Err(err) => {
                studio.home.draft = draft;
                studio.toast(format!("Could not add the task: {err}"));
            }
        }
    }

    if let Some(id) = studio.home.filed {
        if let Some(task) = studio.project.task(id) {
            let title = task.title.clone();
            ui.add_space(12.0);
            filed(ui, studio, id, &title);
        }
    }
}

/// Next steps for a task this page just filed.
fn filed(ui: &mut Ui, studio: &mut Studio, id: u64, title: &str) {
    let p = studio.palette;
    Frame::new()
        .fill(p.accent_soft)
        .corner_radius(12)
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                icons::paint(ui.painter(), rect, Icon::Check, p.accent);
                let runner = studio.project.runner();
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    widgets::strong(ui, &format!("#{id} {title}"), size::BODY);
                    let next = match runner {
                        Some(harness) => {
                            format!("Run it in {} now, or leave it for any agent.", harness.name)
                        }
                        None => {
                            "Start it in Claude Code with the command, or leave it for any agent."
                                .to_string()
                        }
                    };
                    widgets::text(ui, &next, size::SMALL, p.text2);
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::icon_button(ui, Icon::Close, "Dismiss").clicked() {
                        studio.home.filed = None;
                    }
                    if widgets::button(ui, Tone::Secondary, None, "Open").clicked() {
                        studio.run(Command::OpenTask(id));
                    }
                    if let Some(harness) = runner {
                        if widgets::button(ui, Tone::Primary, Some(Icon::Play), "Run")
                            .on_hover_text(format!(
                                "Opens a terminal at the project with {} working on this task.",
                                harness.name
                            ))
                            .clicked()
                        {
                            studio.run(Command::Launch(harness, Some(id)));
                        }
                    } else {
                        let command = HARNESSES_FIRST
                            .start_command(&task_prompt(id))
                            .unwrap_or_else(|| task_prompt(id));
                        if widgets::button(ui, Tone::Primary, Some(Icon::Terminal), "Copy command")
                            .on_hover_text(&command)
                            .clicked()
                        {
                            studio.run(Command::Copy(command, "the Claude Code command"));
                        }
                    }
                });
            });
        });
}

/// Claude Code: the harness this repository ships a config for.
const HARNESSES_FIRST: &Harness = &mer_agents::HARNESSES[0];

fn overview(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let [todo, running, review] = studio.project.open_counts();
    let started = studio.project.modules_started();
    let total = studio.project.modules.len();
    let mut go = None;
    // The cards take the tallest one's height from the last frame, so the row lines up.
    let height_id = ui.id().with("overview-height");
    let height = ui
        .ctx()
        .data(|data| data.get_temp::<f32>(height_id))
        .unwrap_or(0.0);
    let mut tallest = 0.0f32;
    ui.columns(3, |columns| {
        // Board.
        tallest = tallest.max(overview_card(
            &mut columns[0],
            Icon::Tasks,
            "Board",
            height,
            |ui| {
                for (count, state) in [
                    (todo, TaskState::Todo),
                    (running, TaskState::InProgress),
                    (review, TaskState::Review),
                ] {
                    ui.horizontal(|ui| {
                        let (dot, _) = ui.allocate_exact_size(vec2(10.0, 18.0), Sense::hover());
                        ui.painter()
                            .circle_filled(dot.center(), 3.5, p.state(state));
                        widgets::strong(ui, &count.to_string(), size::BODY);
                        widgets::text(
                            ui,
                            &state.label().to_lowercase(),
                            size::SMALL + 0.5,
                            p.text2,
                        );
                    });
                }
            },
        ));
        if link(&mut columns[0], "Open board") {
            go = Some(Command::Go(Page::Tasks));
        }

        // Agents.
        tallest = tallest.max(overview_card(
            &mut columns[1],
            Icon::Agents,
            "Agents",
            height,
            |ui| {
                for status in studio.project.harnesses.iter().take(3) {
                    let (text, color) = match (status.configured, status.installed.is_some()) {
                        (true, true) => ("Ready", p.accent),
                        (true, false) => ("Set up, not installed", p.text3),
                        (false, true) => ("Installed, not set up", p.review),
                        (false, false) => ("Not set up", p.text3),
                    };
                    ui.horizontal(|ui| {
                        let (dot, _) = ui.allocate_exact_size(vec2(10.0, 18.0), Sense::hover());
                        ui.painter().circle_filled(dot.center(), 3.5, color);
                        widgets::text(ui, status.harness.name, size::SMALL + 0.5, p.text);
                        widgets::text(ui, text, size::SMALL, p.text3);
                    });
                }
            },
        ));
        if link(&mut columns[1], "Connect agents") {
            go = Some(Command::Go(Page::Agents));
        }

        // Engine.
        tallest = tallest.max(overview_card(
            &mut columns[2],
            Icon::Engine,
            "Engine",
            height,
            |ui| {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(58.0), Sense::hover());
                    let fraction = started as f32 / total.max(1) as f32;
                    widgets::progress_ring(ui, rect.center(), 24.0, fraction, p.accent);
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        format!("{}%", (fraction * 100.0).round()),
                        theme::strong(size::SMALL),
                        p.text,
                    );
                    ui.vertical(|ui| {
                        ui.add_space(8.0);
                        widgets::strong(ui, &format!("{started} of {total}"), size::BODY);
                        widgets::text(ui, "modules started", size::SMALL + 0.5, p.text2);
                    });
                });
            },
        ));
        if link(&mut columns[2], "Explore modules") {
            go = Some(Command::Go(Page::Engine));
        }
    });
    if (tallest - height).abs() > 0.5 {
        ui.ctx()
            .data_mut(|data| data.insert_temp(height_id, tallest));
        ui.ctx().request_repaint();
    }
    if let Some(command) = go {
        studio.run(command);
    }
}

/// A card at least `height` tall. Returns the height its content needs.
fn overview_card(
    ui: &mut Ui,
    icon: Icon,
    title: &str,
    height: f32,
    body: impl FnOnce(&mut Ui),
) -> f32 {
    let p = theme::palette(ui.ctx());
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
            icons::paint(ui.painter(), rect, icon, p.text2);
            widgets::strong(ui, title, size::HEADING);
        });
        ui.add_space(6.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        body(ui);
        // Not `set_min_height`: that measures from the cursor, which is below the content now.
        let needed = ui.min_rect().height();
        if height > needed {
            ui.add_space((height - needed - ui.spacing().item_spacing.y).max(0.0));
        }
        needed
    })
    .inner
}

fn link(ui: &mut Ui, label: &str) -> bool {
    ui.add_space(2.0);
    widgets::button(ui, Tone::Ghost, Some(Icon::ChevronRight), label).clicked()
}

fn review(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let waiting: Vec<(u64, String, String)> = studio
        .project
        .tasks
        .iter()
        .filter(|task| task.state == TaskState::Review)
        .map(|task| {
            let by = task
                .notes
                .iter()
                .rev()
                .find(|note| note.state == Some(TaskState::Review))
                .map(|note| harness_name(&note.author))
                .unwrap_or_default();
            (task.id, task.title.clone(), by)
        })
        .collect();
    if waiting.is_empty() {
        return;
    }
    widgets::section(ui, "WAITING FOR YOUR REVIEW");
    ui.add_space(4.0);
    for (id, title, by) in waiting {
        let (rect, response) = widgets::row(ui, 44.0, false);
        let mut child =
            ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(12.0, 0.0))));
        child.horizontal_centered(|ui| {
            widgets::pill(ui, "In review", p.review);
            widgets::text(ui, &format!("#{id}"), size::BODY, p.text3);
            widgets::text(ui, &title, size::BODY, p.text);
            if !by.is_empty() {
                widgets::text(ui, &format!("from {by}"), size::SMALL, p.text3);
            }
        });
        if response.clicked() {
            studio.run(Command::OpenTask(id));
        }
    }
    ui.add_space(24.0);
}

fn activity(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    widgets::section(ui, "RECENT AGENT ACTIVITY");
    ui.add_space(4.0);
    let entries: Vec<_> = studio
        .project
        .activity
        .iter()
        .rev()
        .take(6)
        .cloned()
        .collect();
    if entries.is_empty() {
        widgets::paragraph(
            ui,
            "No tool calls yet. When Claude Code or another agent uses the engine, each call shows up here.",
            p.text3,
        );
        return;
    }
    for entry in entries {
        let (rect, response) = widgets::row(ui, 34.0, false);
        let mut child =
            ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(12.0, 0.0))));
        child.horizontal_centered(|ui| {
            let color = match entry.outcome {
                Outcome::Ok => p.accent,
                Outcome::Error => p.danger,
                Outcome::Denied => p.review,
            };
            let (dot, _) = ui.allocate_exact_size(vec2(8.0, 16.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 3.0, color);
            widgets::text(ui, &harness_name(&entry.client), size::SMALL + 0.5, p.text2);
            ui.label(
                egui::RichText::new(&entry.tool)
                    .font(theme::mono(size::SMALL))
                    .color(p.text),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                widgets::text(ui, &widgets::ago(entry.at_ms), size::SMALL, p.text3);
            });
        });
        if response.clicked() {
            studio.run(Command::Go(Page::Agents));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_come_from_the_first_line() {
        assert_eq!(title_of("\n  Add a stall \nwith coins"), "Add a stall");
        let long = "word ".repeat(30);
        let title = title_of(&long);
        assert!(
            title.ends_with("...") && title.chars().count() <= 80,
            "{title}"
        );
        assert_eq!(kind_label(TaskKind::SpecChange), "Spec change");
    }
}
