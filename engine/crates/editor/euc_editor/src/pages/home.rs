//! Home: say what to build, see what needs you, and see what agents are doing.

use std::time::{Duration, Instant};

use egui::{
    pos2, vec2, Align, Frame, Key, KeyboardShortcut, Layout, Margin, Modifiers, Rect, Sense,
    Stroke, Ui, Vec2,
};
use euc_agent_surface::Outcome;
use euc_agents::{task_prompt, Harness, Task, TaskKind, TaskMeta, TaskState};

use crate::icons::{self, Icon};
use crate::pages::tasks::model::{count, rank, Standing};
use crate::shell::harness_name;
use crate::studio::{Command, Page, Studio};
use crate::theme::{self, size};
use crate::widgets::{self, Tone};

#[derive(Default)]
pub struct State {
    pub draft: String,
    pub kind: TaskKind,
    /// The milestone the next task is for. Optional.
    pub milestone: String,
    /// Put the cursor in the composer on the next frame, and scroll it into view.
    pub focus: bool,
    /// The task this page just filed and when, to offer next steps for a while.
    pub filed: Option<(u64, Instant)>,
    waiting: Option<Waiting>,
}

/// How long the "filed" card stays while its task waits to start.
const FILED_FOR: Duration = Duration::from_secs(120);

/// How many tasks waiting for review Home lists before "Review all".
const WAITING_ROWS: usize = 8;

/// The tasks waiting for review that Home lists, rebuilt when the tasks or the person change.
struct Waiting {
    key: (u64, String),
    total: usize,
    rows: Vec<WaitingRow>,
}

struct WaitingRow {
    id: u64,
    title: String,
    by: String,
    /// Who must approve it, when the person may not.
    needs: Option<String>,
    named: bool,
    failing: bool,
}

impl Waiting {
    fn build(studio: &Studio) -> Self {
        let project = &studio.project;
        let person = project.person.trim();
        let mut found: Vec<(&Task, Standing)> = project
            .tasks
            .iter()
            .filter(|task| task.state == TaskState::Review)
            .map(|task| {
                let standing = Standing::of(task, &project.people, &project.changes.files, person);
                (task, standing)
            })
            .collect();
        // Tasks this person may approve first, then the riskiest.
        found.sort_by_key(|(task, standing)| (standing.refused.is_some(), rank(task, standing)));
        let rows = found
            .iter()
            .take(WAITING_ROWS)
            .map(|(task, standing)| WaitingRow {
                id: task.id,
                title: task.title.clone(),
                by: task
                    .notes
                    .iter()
                    .rev()
                    .find(|note| note.state == Some(TaskState::Review))
                    .map(|note| harness_name(&note.author))
                    .unwrap_or_default(),
                needs: standing.refused.as_ref().map(|_| {
                    if standing.required.is_empty() {
                        "a named person".to_string()
                    } else {
                        standing.required.join(" or ")
                    }
                }),
                named: standing.needs_named(task),
                failing: standing.failing > 0,
            })
            .collect();
        Self {
            key: (project.generation, person.to_string()),
            total: found.len(),
            rows,
        }
    }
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

/// A title from what the person wrote: their first line, cut to 80 characters. A draft that
/// starts with a place, as "Ask for a change" writes them (`In art/stall.png: brighter`), takes
/// its title from the words after it, with the file's name.
pub fn title_of(text: &str) -> String {
    let Some((place, words)) = split_place(text) else {
        return cut(first_line(text), 80);
    };
    let name = place.rsplit('/').next().unwrap_or(place);
    let line = first_line(words);
    if line.is_empty() {
        return cut(&format!("Change {name}"), 80);
    }
    let mut chars = line.chars();
    let first: String = chars
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .collect();
    let line = format!("{first}{}", chars.as_str());
    let room = 80usize.saturating_sub(name.chars().count() + 3);
    format!("{} ({name})", cut(&line, room))
}

fn first_line(text: &str) -> &str {
    text.lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim()
}

/// `In <path>: <words>` split into the path and the words.
fn split_place(text: &str) -> Option<(&str, &str)> {
    let rest = text.trim_start().strip_prefix("In ")?;
    let (place, words) = rest.split_once(':')?;
    let place = place.trim();
    let path = (place.contains('/') || place.contains('.')) && !place.contains(' ');
    path.then_some((place, words))
}

/// `text` cut at a word to at most `max` characters, with "..." when cut.
fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max.saturating_sub(3)).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
    format!("{cut}...")
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    egui::ScrollArea::vertical()
        .id_salt("home")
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
                    new_game(ui, studio);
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

    let game = studio.game().map(str::to_string);
    let state = &mut studio.home;
    let mut submit = false;
    let focused = ui.memory(|memory| memory.has_focus(egui::Id::new("composer")));
    let composer = Frame::new()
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
            if state.focus {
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
                ui.add(
                    egui::TextEdit::singleline(&mut state.milestone)
                        .id(egui::Id::new("composer-milestone"))
                        .hint_text(egui::RichText::new("Milestone (optional)").color(p.text3))
                        .font(theme::body(size::SMALL + 0.5))
                        .desired_width(150.0),
                )
                .on_hover_text("The roadmap milestone it is for, such as P1 M2");
                if let Some(game) = &game {
                    widgets::text(ui, &format!("for {game}"), size::SMALL, p.text3)
                        .on_hover_text("Tasks go to the game picked in the sidebar");
                }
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
                    if ui.available_width() > 150.0 {
                        widgets::text(ui, "Shift Enter for a new line", size::TINY, p.text3);
                    }
                });
            });
        })
        .response;
    // Ctrl N and New task land here from anywhere: bring the composer into view.
    if std::mem::take(&mut studio.home.focus) {
        ui.scroll_to_rect(composer.rect, Some(Align::Center));
    }

    if submit && !studio.home.draft.trim().is_empty() {
        let draft = std::mem::take(&mut studio.home.draft);
        let kind = studio.home.kind;
        let meta = TaskMeta {
            game: game.unwrap_or_default(),
            milestone: studio.home.milestone.trim().to_string(),
            ..TaskMeta::default()
        };
        match studio
            .project
            .create_task_with(&title_of(&draft), draft.trim(), kind, meta)
        {
            Ok(id) => {
                studio.home.filed = Some((id, Instant::now()));
                studio.toast(format!("Task #{id} is on the board"));
            }
            Err(err) => {
                studio.home.draft = draft;
                studio.toast(format!("Could not add the task: {err}"));
            }
        }
    }

    // The card stays while the task waits to start, for a couple of minutes.
    if let Some((id, at)) = studio.home.filed {
        let waiting = studio
            .project
            .task(id)
            .filter(|task| matches!(task.state, TaskState::Todo | TaskState::InProgress))
            .map(|task| task.title.clone());
        match waiting {
            Some(title) if at.elapsed() < FILED_FOR => {
                ui.add_space(12.0);
                filed(ui, studio, id, &title);
            }
            _ => studio.home.filed = None,
        }
    }
}

/// Next steps for a task this page just filed. The buttons are laid out first, so the words
/// take what is left and wrap there instead of running under them.
fn filed(ui: &mut Ui, studio: &mut Studio, id: u64, title: &str) {
    let p = studio.palette;
    Frame::new()
        .fill(p.accent_soft)
        .corner_radius(12)
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                icons::paint(ui.painter(), rect, Icon::Check, p.accent);
                let runner = studio.project.runner();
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
                    ui.add_space(8.0);
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(format!("#{id} {title}"))
                                    .font(theme::strong(size::BODY))
                                    .color(p.text),
                            )
                            .truncate(),
                        );
                        let next = match runner {
                            Some(harness) => format!(
                                "Run it in {} now, or leave it for any agent.",
                                harness.name
                            ),
                            None => "Start it in Claude Code with the command, or leave it for any agent."
                                .to_string(),
                        };
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(next)
                                    .font(theme::body(size::SMALL))
                                    .color(p.text2),
                            )
                            .wrap(),
                        );
                    });
                });
            });
        });
}

/// Claude Code: the harness this repository ships a config for.
const HARNESSES_FIRST: &Harness = &euc_agents::HARNESSES[0];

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
                    let state = crate::pages::agents::state_of(studio, status);
                    let (text, color) = (state.label, state.tone.color(&p));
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

/// A line that opens the new-game questions. It says more when the project has no game.
fn new_game(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    ui.add_space(10.0);
    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
        let words = if studio.project.games.is_empty() {
            "No game yet. A few questions set up its modules and settings."
        } else {
            "Starting another game? A few questions set up its modules and settings."
        };
        widgets::text(ui, words, size::SMALL + 0.5, p.text2);
        if widgets::button(ui, Tone::Ghost, Some(Icon::Plus), "New game").clicked() {
            studio.run(Command::NewGame);
        }
    });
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

/// The first few tasks waiting for review: the ones this person may approve first, then the
/// riskiest. "Review all" opens the Review page with the rest.
fn review(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let key = (
        studio.project.generation,
        studio.project.person.trim().to_string(),
    );
    if studio.home.waiting.as_ref().map(|w| &w.key) != Some(&key) {
        studio.home.waiting = Some(Waiting::build(studio));
    }
    let Some(waiting) = studio.home.waiting.take() else {
        return;
    };
    if waiting.total == 0 {
        studio.home.waiting = Some(waiting);
        return;
    }
    let mut go = None;
    ui.horizontal(|ui| {
        widgets::section(ui, "WAITING FOR YOUR REVIEW");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let label = if waiting.total > waiting.rows.len() {
                format!("Review all {}", count(waiting.total))
            } else {
                "Open Review".to_string()
            };
            if widgets::button(ui, Tone::Ghost, Some(Icon::ChevronRight), &label)
                .on_hover_text("Every task in review, grouped and riskiest first")
                .clicked()
            {
                go = Some(Command::Go(Page::Review));
            }
        });
    });
    ui.add_space(2.0);
    for row in &waiting.rows {
        let (rect, response) = widgets::row(ui, 40.0, false);
        let painter = ui.painter();
        let y = rect.center().y;
        painter.circle_filled(pos2(rect.left() + 14.0, y), 3.5, p.review);
        let id = painter.layout_no_wrap(
            format!("#{}", row.id),
            theme::body(size::SMALL + 0.5),
            p.text3,
        );
        let id_w = id.size().x;
        painter.galley(pos2(rect.left() + 26.0, y - id.size().y / 2.0), id, p.text3);
        // The right side first, so the title takes what is left and never runs off.
        let mut right = rect.right() - 12.0;
        let side = match &row.needs {
            Some(who) => format!("needs {who}"),
            None if !row.by.is_empty() => format!("from {}", row.by),
            None => String::new(),
        };
        if !side.is_empty() {
            let galley = widgets::truncated(
                painter,
                &side,
                theme::body(size::SMALL),
                p.text3,
                (rect.width() * 0.32).max(60.0),
            );
            right -= galley.size().x;
            painter.galley(pos2(right, y - galley.size().y / 2.0), galley, p.text3);
            right -= 10.0;
        }
        if row.failing {
            painter.circle_filled(pos2(right - 4.0, y), 3.5, p.danger);
            right -= 14.0;
        }
        if row.named {
            icons::paint(
                painter,
                Rect::from_center_size(pos2(right - 6.0, y), Vec2::splat(13.0)),
                Icon::Lock,
                p.review,
            );
            right -= 18.0;
        }
        let left = rect.left() + 26.0 + id_w + 8.0;
        widgets::paint_truncated_centered(
            painter,
            pos2(left, y),
            &row.title,
            theme::body(size::BODY),
            if row.needs.is_some() { p.text2 } else { p.text },
            (right - left - 8.0).max(20.0),
        );
        let mut hint = row.title.clone();
        if row.named {
            hint.push_str("\nNeeds a named person.");
        }
        if row.failing {
            hint.push_str("\nHas failing checks.");
        }
        if response.on_hover_text(hint).clicked() {
            go = Some(Command::OpenTask(row.id));
        }
    }
    ui.add_space(24.0);
    studio.home.waiting = Some(waiting);
    if let Some(command) = go {
        studio.run(command);
    }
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

    #[test]
    fn asked_changes_take_the_title_from_the_words() {
        assert_eq!(
            title_of("In engine/games/aus-vegas/city/facade.png: make the neon warmer"),
            "Make the neon warmer (facade.png)"
        );
        assert_eq!(
            title_of("In art/stall.png: \nbrighter coins\nand a sign"),
            "Brighter coins (stall.png)"
        );
        assert_eq!(title_of("In art/stall.png: "), "Change stall.png");
        assert_eq!(
            title_of("In the morning: open the stall"),
            "In the morning: open the stall",
            "words, not a path"
        );
        let long = format!("In a/b.png: {}", "word ".repeat(30));
        let title = title_of(&long);
        assert!(
            title.ends_with("... (b.png)") && title.chars().count() <= 80,
            "{title}"
        );
    }
}
