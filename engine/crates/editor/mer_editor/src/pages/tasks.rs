//! Tasks: the board people and agents share, one lane per state. Lanes draw only the cards in
//! view and keep their filtered order until the tasks or the filters change, so a board of
//! thousands idles like a page of ten.

mod detail;
mod evidence;
pub mod model;

use std::collections::HashMap;
use std::sync::Arc;

use egui::{pos2, vec2, Color32, Galley, Painter, Rect, Sense, Stroke, StrokeKind, Ui};
use mer_agents::{Priority, Risk, Task, TaskKind, TaskState};

pub use detail::{close_detail, detail};
use model::{count, haystack, Facets, Filter, GameFilter, Query};

use crate::icons::{self, Icon};
use crate::pages::home::kind_label;
use crate::shell::{self, harness_name};
use crate::studio::{Command, Page, Studio};
use crate::theme::{self, radius, size, Palette};
use crate::widgets::{self, Tone};

#[derive(Default)]
pub struct State {
    pub selected: Option<u64>,
    pub filter: Filter,
    pub show_cancelled: bool,
    board: Board,
    detail: detail::Detail,
}

const LANES: [TaskState; 4] = [
    TaskState::Todo,
    TaskState::InProgress,
    TaskState::Review,
    TaskState::Done,
];

/// Every card is this tall, so a lane can draw only the rows in view.
const CARD_H: f32 = 108.0;
const CARD_GAP: f32 = 8.0;
/// Lanes shrink to this, then the board scrolls sideways.
const LANE_MIN: f32 = 232.0;
const LANE_GAP: f32 = 12.0;

/// What the board derives from the tasks, rebuilt only when they or the filters change.
#[derive(Default)]
struct Board {
    /// The project generation the counts, facets and search text are for.
    generation: Option<u64>,
    /// Lower-case search text per task, with the time and note count it was made from.
    hay: HashMap<u64, (u64, usize, String)>,
    facets: Facets,
    open_total: usize,
    cancelled: usize,
    /// What the lanes were filtered with.
    key: Option<(u64, Filter, bool, Option<String>)>,
    lanes: [Vec<u64>; 4],
    open_shown: usize,
    /// Every id in a lane, sorted, to tell whether the selection is hidden.
    shown: Vec<u64>,
}

impl Board {
    fn refresh(&mut self, studio_tasks: &[Task], games: &[String], generation: u64) {
        if self.generation == Some(generation) {
            return;
        }
        self.generation = Some(generation);
        let mut hay = std::mem::take(&mut self.hay);
        let mut fresh = HashMap::with_capacity(studio_tasks.len());
        for task in studio_tasks {
            let stamp = (task.updated_ms, task.notes.len());
            let text = match hay.remove(&task.id) {
                Some((at, notes, text)) if (at, notes) == stamp => text,
                _ => haystack(task),
            };
            fresh.insert(task.id, (stamp.0, stamp.1, text));
        }
        self.hay = fresh;
        self.facets = Facets::of(studio_tasks, games);
        self.open_total = studio_tasks.iter().filter(|t| t.state.is_open()).count();
        self.cancelled = studio_tasks
            .iter()
            .filter(|t| t.state == TaskState::Cancelled)
            .count();
        self.key = None;
    }

    fn filter(
        &mut self,
        tasks: &[Task],
        filter: &Filter,
        show_cancelled: bool,
        active: Option<&str>,
    ) {
        let key = (
            self.generation.unwrap_or(0),
            filter.clone(),
            show_cancelled,
            active.map(str::to_string),
        );
        if self.key.as_ref() == Some(&key) {
            return;
        }
        let query = Query::parse(&filter.text);
        let mut lanes: [Vec<&Task>; 4] = Default::default();
        for task in tasks {
            let lane = match task.state {
                TaskState::Todo => 0,
                TaskState::InProgress => 1,
                TaskState::Review => 2,
                TaskState::Done => 3,
                TaskState::Cancelled if show_cancelled => 3,
                TaskState::Cancelled => continue,
            };
            let hay = self.hay.get(&task.id).map_or("", |(_, _, text)| text);
            if filter.keeps(task, hay, &query, active) {
                lanes[lane].push(task);
            }
        }
        self.open_shown = lanes[..3].iter().map(Vec::len).sum();
        self.lanes = lanes.map(|mut lane| {
            lane.sort_by_key(|task| std::cmp::Reverse((task.updated_ms, task.id)));
            lane.into_iter().map(|task| task.id).collect()
        });
        self.shown = self.lanes.iter().flatten().copied().collect();
        self.shown.sort_unstable();
        self.key = Some(key);
    }
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let generation = studio.project.generation;
    let active = studio.game().map(str::to_string);
    let state = &mut studio.tasks;
    state
        .board
        .refresh(&studio.project.tasks, &studio.project.games, generation);
    state.board.filter(
        &studio.project.tasks,
        &state.filter,
        state.show_cancelled,
        active.as_deref(),
    );
    let b = &state.board;
    let subtitle = if b.open_shown == b.open_total {
        format!(
            "The board people and agents share. {} open.",
            count(b.open_total)
        )
    } else {
        format!(
            "{} of {} open, filtered.",
            count(b.open_shown),
            count(b.open_total)
        )
    };
    shell::header(ui, "Tasks", &subtitle, |ui| {
        if widgets::button(ui, Tone::Primary, Some(Icon::Plus), "New task").clicked() {
            studio.run(Command::NewTask);
        }
        widgets::search_field(
            ui,
            &mut studio.tasks.filter.text,
            "Filter, or #123 for one task",
            240.0,
        )
        .on_hover_text("Matches titles, intent, notes, authors and plan fields");
    });

    if studio.project.tasks.is_empty() {
        widgets::empty_state(
            ui,
            Icon::Tasks,
            "No tasks yet",
            "Describe what you want on Home, or ask an agent to file tasks with tasks_create. Each task is a file in .eucalyptus/tasks/.",
        );
        return;
    }

    filters(ui, studio, active.as_deref());
    hidden_selection(ui, studio);
    ui.add_space(8.0);
    board(ui, studio);
}

/// The filter chips under the header.
fn filters(ui: &mut Ui, studio: &mut Studio, active: Option<&str>) {
    let facets = studio.tasks.board.facets.clone();
    let cancelled = studio.tasks.board.cancelled;
    let filter = &mut studio.tasks.filter;
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 28,
            right: 20,
            top: 0,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                let kinds: Vec<(TaskKind, String)> = TaskKind::ALL
                    .into_iter()
                    .map(|kind| (kind, kind_label(kind)))
                    .collect();
                menu(ui, "Kind", &mut filter.kind, &kinds, "");

                // The game: the active one by default, tasks with no game always show.
                let game_label = match &filter.game {
                    GameFilter::Active => match active {
                        Some(game) => format!("Game: {game}"),
                        None => "All games".to_string(),
                    },
                    GameFilter::All => "All games".to_string(),
                    GameFilter::Only(game) => format!("Game: {game}"),
                };
                let on = filter.game != GameFilter::Active;
                let response = widgets::chip(ui, &game_label, on).on_hover_text(
                    "The game picked in the sidebar, by default. Tasks with no game always show.",
                );
                egui::Popup::menu(&response).show(|ui| {
                    ui.set_min_width(180.0);
                    if let Some(game) = active {
                        if ui
                            .selectable_label(
                                filter.game == GameFilter::Active,
                                format!("{game} (the sidebar's game)"),
                            )
                            .clicked()
                        {
                            filter.game = GameFilter::Active;
                        }
                    }
                    if ui
                        .selectable_label(filter.game == GameFilter::All, "All games")
                        .clicked()
                    {
                        filter.game = GameFilter::All;
                    }
                    for game in facets.games.iter().filter(|g| Some(g.as_str()) != active) {
                        let picked = filter.game == GameFilter::Only(game.clone());
                        if ui.selectable_label(picked, game).clicked() {
                            filter.game = GameFilter::Only(game.clone());
                        }
                    }
                });

                let text = |values: &[String]| -> Vec<(String, String)> {
                    values.iter().map(|v| (v.clone(), v.clone())).collect()
                };
                menu(
                    ui,
                    "Milestone",
                    &mut filter.milestone,
                    &text(&facets.milestones),
                    "No task has a milestone yet. Set one in a task's Plan.",
                );
                menu(
                    ui,
                    "Area",
                    &mut filter.area,
                    &text(&facets.areas),
                    "No task has an area yet. Set one in a task's Plan.",
                );
                menu(
                    ui,
                    "Chapter",
                    &mut filter.chapter,
                    &text(&facets.chapters),
                    "No task has a chapter yet. Set one in a task's Plan.",
                );
                menu(
                    ui,
                    "Assignee",
                    &mut filter.assignee,
                    &text(&facets.assignees),
                    "No task is assigned yet. Set one in a task's Plan.",
                );
                let priorities: Vec<(Priority, String)> = Priority::ALL
                    .into_iter()
                    .map(|p| (p, p.label().to_string()))
                    .collect();
                menu(ui, "Priority", &mut filter.priority, &priorities, "");
                let risks: Vec<(Risk, String)> = Risk::ALL
                    .into_iter()
                    .map(|r| (r, r.label().to_string()))
                    .collect();
                menu(ui, "Risk", &mut filter.risk, &risks, "");

                if cancelled > 0
                    && widgets::chip(
                        ui,
                        &format!("Cancelled {}", count(cancelled)),
                        studio.tasks.show_cancelled,
                    )
                    .on_hover_text("Show cancelled tasks in the Done lane")
                    .clicked()
                {
                    studio.tasks.show_cancelled = !studio.tasks.show_cancelled;
                }
                if filter.is_set()
                    && widgets::button(ui, Tone::Ghost, Some(Icon::Close), "Clear").clicked()
                {
                    *filter = Filter::default();
                }
            });
        });
}

/// A chip that opens a menu of `options`. Greyed out, with `empty` as its tooltip, when there
/// is nothing to pick.
fn menu<T: Clone + PartialEq>(
    ui: &mut Ui,
    title: &str,
    value: &mut Option<T>,
    options: &[(T, String)],
    empty: &str,
) {
    let current = value
        .as_ref()
        .and_then(|value| options.iter().find(|(option, _)| option == value))
        .map(|(_, label)| label.as_str());
    let label = match current {
        Some(label) => format!("{title}: {label}"),
        None => title.to_string(),
    };
    if options.is_empty() {
        ui.add_enabled_ui(false, |ui| {
            widgets::chip(ui, &label, false).on_disabled_hover_text(empty);
        });
        return;
    }
    let response = widgets::chip(ui, &label, current.is_some());
    egui::Popup::menu(&response).show(|ui| {
        ui.set_min_width(160.0);
        egui::ScrollArea::vertical()
            .id_salt(("filter-menu", title))
            .max_height(320.0)
            .show(ui, |ui| {
                if ui
                    .selectable_label(value.is_none(), format!("Any {}", title.to_lowercase()))
                    .clicked()
                {
                    *value = None;
                }
                for (option, label) in options {
                    let on = value.as_ref() == Some(option);
                    if ui.selectable_label(on, label).clicked() {
                        *value = Some(option.clone());
                    }
                }
            });
    });
}

/// Says so when the open task is hidden by the filters, with a way to show it.
fn hidden_selection(ui: &mut Ui, studio: &mut Studio) {
    let Some(id) = studio.tasks.selected else {
        return;
    };
    let hidden = studio.project.task(id).is_some()
        && studio.tasks.board.shown.binary_search(&id).is_err()
        && (studio.project.task(id).map(|t| t.state) != Some(TaskState::Cancelled)
            || studio.tasks.show_cancelled);
    if !hidden {
        return;
    }
    let p = studio.palette;
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(30.0);
        widgets::text(
            ui,
            &format!("#{id} is open on the right but hidden by the filters."),
            size::SMALL,
            p.text3,
        );
        if widgets::button(ui, Tone::Ghost, None, "Show all tasks").clicked() {
            studio.tasks.filter = Filter {
                game: GameFilter::All,
                ..Filter::default()
            };
        }
    });
}

fn board(ui: &mut Ui, studio: &mut Studio) {
    let body = ui.available_rect_before_wrap();
    let body = Rect::from_min_max(body.min + vec2(20.0, 0.0), body.max - vec2(20.0, 12.0));
    ui.allocate_rect(body, Sense::hover());
    let natural = (body.width() - LANE_GAP * 3.0) / 4.0;
    let lane_w = natural.max(LANE_MIN);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body));
    if natural >= LANE_MIN {
        lanes(&mut child, studio, body, lane_w);
        return;
    }
    // Too narrow for four lanes: they keep their least width and the board scrolls sideways.
    egui::ScrollArea::horizontal()
        .id_salt("board")
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            let size = vec2(lane_w * 4.0 + LANE_GAP * 3.0, ui.available_height() - 10.0);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            lanes(ui, studio, rect, lane_w);
        });
}

fn lanes(ui: &mut Ui, studio: &mut Studio, rect: Rect, lane_w: f32) {
    let mut clicked = None;
    for (index, state) in LANES.into_iter().enumerate() {
        let lane_rect = Rect::from_min_size(
            pos2(rect.left() + index as f32 * (lane_w + LANE_GAP), rect.top()),
            vec2(lane_w, rect.height()),
        );
        if let Some(id) = lane(ui, studio, index, state, lane_rect) {
            clicked = Some(id);
        }
    }
    if let Some(id) = clicked {
        let again = studio.tasks.selected == Some(id);
        studio.tasks.selected = if again { None } else { Some(id) };
    }
}

/// One lane. Returns the card clicked.
fn lane(ui: &mut Ui, studio: &Studio, index: usize, state: TaskState, rect: Rect) -> Option<u64> {
    let p = studio.palette;
    ui.painter().rect_filled(rect, radius::CARD, p.hover);
    let ids = &studio.tasks.board.lanes[index];
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(10.0)));
    child.horizontal(|ui| {
        let (dot, _) = ui.allocate_exact_size(vec2(10.0, 20.0), Sense::hover());
        ui.painter()
            .circle_filled(dot.center(), 4.0, p.state(state));
        widgets::strong(ui, state.label(), size::BODY);
        widgets::text(ui, &count(ids.len()), size::SMALL, p.text3);
    });
    child.add_space(4.0);
    if ids.is_empty() {
        child.add_space(8.0);
        child.vertical_centered(|ui| {
            widgets::text(ui, "Nothing here", size::SMALL, p.text3);
        });
        return None;
    }
    let mut clicked = None;
    child.spacing_mut().item_spacing.y = CARD_GAP;
    egui::ScrollArea::vertical()
        .id_salt(("lane", state.as_str()))
        .auto_shrink([false, false])
        .show_rows(&mut child, CARD_H, ids.len(), |ui, range| {
            let width = ui.available_width();
            for &id in &ids[range] {
                let Some(task) = studio.project.task(id) else {
                    ui.allocate_exact_size(vec2(width, CARD_H), Sense::hover());
                    continue;
                };
                if card(ui, studio, task, width).clicked() {
                    clicked = Some(id);
                }
            }
        });
    clicked
}

/// A small rounded tag, painted from `left_center`. Returns its rect.
fn tag(painter: &Painter, left_center: egui::Pos2, text: &str, color: Color32) -> Rect {
    let galley = painter.layout_no_wrap(text.to_string(), theme::strong(size::TINY), color);
    let rect = Rect::from_min_size(
        left_center - vec2(0.0, 10.0),
        vec2(galley.size().x + 14.0, 20.0),
    );
    painter.rect_filled(rect, radius::PILL, color.gamma_multiply(0.14));
    painter.galley(
        pos2(rect.left() + 7.0, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    rect
}

fn tag_width(painter: &Painter, text: &str) -> f32 {
    painter
        .layout_no_wrap(text.to_string(), theme::strong(size::TINY), Color32::WHITE)
        .size()
        .x
        + 14.0
}

/// The title on at most two lines, cut with an ellipsis.
fn title_galley(painter: &Painter, text: &str, width: f32, color: Color32) -> Arc<Galley> {
    let mut job = egui::text::LayoutJob::single_section(
        text.to_string(),
        egui::TextFormat::simple(theme::strong(size::BODY - 0.5), color),
    );
    job.wrap = egui::text::TextWrapping {
        max_width: width,
        max_rows: 2,
        break_anywhere: false,
        overflow_character: Some('…'),
    };
    painter.layout_job(job)
}

/// Who filed the task, and who last moved it when that was someone else.
pub fn attribution(task: &Task) -> String {
    let creator = harness_name(&task.created_by);
    let mover = task
        .notes
        .iter()
        .rev()
        .find(|note| note.state.is_some())
        .map(|note| harness_name(&note.author));
    match mover {
        Some(mover) if mover != creator => format!("{creator} · moved by {mover}"),
        _ => creator,
    }
}

/// Risk and priority marks that are not the default: text and colour.
pub fn marks(task: &Task, p: &Palette) -> Vec<(&'static str, Color32, &'static str)> {
    let mut marks = Vec::new();
    match task.meta.priority {
        Priority::Urgent => marks.push(("Urgent", p.danger, "Priority: urgent")),
        Priority::High => marks.push(("High", p.review, "Priority: high")),
        Priority::Low => marks.push(("Low", p.text3, "Priority: low")),
        Priority::Normal => {}
    }
    match task.meta.risk {
        Risk::HumanRequired => marks.push((
            "Named person",
            p.review,
            "Risk: a named person must approve it",
        )),
        Risk::ReviewRequired => marks.push((
            "Needs review",
            p.text2,
            "Risk: a person reviews it before it merges",
        )),
        Risk::Autonomous => {}
    }
    marks
}

/// One card, painted at a fixed size.
fn card(ui: &mut Ui, studio: &Studio, task: &Task, width: f32) -> egui::Response {
    let p = studio.palette;
    let (rect, response) = ui.allocate_exact_size(vec2(width, CARD_H), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let selected = studio.tasks.selected == Some(task.id);
    let hovered = response.contains_pointer();
    let stroke = if selected {
        Stroke::new(1.0, p.accent)
    } else if hovered {
        Stroke::new(1.0, p.border_strong)
    } else {
        Stroke::new(1.0, p.border)
    };
    let painter = ui.painter().clone();
    painter.rect(rect, 10, p.surface, stroke, StrokeKind::Inside);
    let inner = rect.shrink2(vec2(12.0, 11.0));

    // The top line: number and kind on the left, marks on the right.
    let top = inner.top() + 10.0;
    let mut right = inner.right();
    let mut hints: Vec<(Rect, String)> = Vec::new();
    let failing = task
        .checks
        .iter()
        .filter(|check| check.outcome == mer_agents::CheckOutcome::Fail)
        .count();
    if failing > 0 {
        let center = pos2(right - 4.0, top);
        painter.circle_filled(center, 4.0, p.danger);
        hints.push((
            Rect::from_center_size(center, vec2(12.0, 12.0)),
            format!(
                "{failing} failing {}",
                if failing == 1 { "check" } else { "checks" }
            ),
        ));
        right -= 14.0;
    }
    for (text, color, hint) in marks(task, &p) {
        let w = tag_width(&painter, text);
        let rect = tag(&painter, pos2(right - w, top), text, color);
        hints.push((rect, hint.to_string()));
        right -= w + 4.0;
    }
    let id_galley =
        painter.layout_no_wrap(format!("#{}", task.id), theme::body(size::SMALL), p.text3);
    let mut x = inner.left();
    let id_w = id_galley.size().x;
    painter.galley(pos2(x, top - id_galley.size().y / 2.0), id_galley, p.text3);
    x += id_w + 6.0;
    let kind = kind_label(task.kind);
    if x + tag_width(&painter, &kind) <= right - 4.0 {
        x = tag(&painter, pos2(x, top), &kind, p.text2).right() + 4.0;
    }
    let flag = if task.state == TaskState::Cancelled {
        Some(("Cancelled", p.danger, "This task was cancelled"))
    } else if task.changes_requested() {
        Some((
            "Changes requested",
            p.review,
            "A person sent it back from review",
        ))
    } else {
        None
    };
    if let Some((text, color, hint)) = flag {
        let rect = if x + tag_width(&painter, text) <= right - 4.0 {
            tag(&painter, pos2(x, top), text, color)
        } else {
            let center = pos2(x + 6.0, top);
            icons::paint(
                &painter,
                Rect::from_center_size(center, vec2(13.0, 13.0)),
                Icon::Refresh,
                color,
            );
            Rect::from_center_size(center, vec2(14.0, 14.0))
        };
        hints.push((rect, format!("{text}: {hint}")));
    }

    // The title.
    let title = title_galley(&painter, &task.title, inner.width(), p.text);
    painter.galley(pos2(inner.left(), inner.top() + 24.0), title, p.text);

    // The bottom line: who and when, then milestone and area on the right.
    let bottom = inner.bottom() - 9.0;
    let mut right = inner.right();
    for value in [&task.meta.area, &task.meta.milestone] {
        if value.is_empty() {
            continue;
        }
        let w = tag_width(&painter, value).min(110.0);
        if right - w < inner.left() + 90.0 {
            break;
        }
        let shown = if tag_width(&painter, value) > 110.0 {
            let mut cut: String = value.chars().take(12).collect();
            cut.push('…');
            cut
        } else {
            value.to_string()
        };
        let rect = tag(&painter, pos2(right - w, bottom), &shown, p.accent);
        hints.push((rect, value.to_string()));
        right -= w + 4.0;
    }
    // The time keeps its place; who did it is cut to fit before it.
    let when = painter.layout_no_wrap(
        format!(" · {}", widgets::ago(task.updated_ms)),
        theme::body(size::SMALL),
        p.text3,
    );
    let room = (right - inner.left() - 6.0 - when.size().x).max(20.0);
    let who = widgets::truncated(
        &painter,
        &attribution(task),
        theme::body(size::SMALL),
        p.text3,
        room,
    );
    let who_w = who.size().x;
    painter.galley(
        pos2(inner.left(), bottom - who.size().y / 2.0),
        who,
        p.text3,
    );
    painter.galley(
        pos2(inner.left() + who_w, bottom - when.size().y / 2.0),
        when,
        p.text3,
    );

    if hovered {
        for (index, (rect, hint)) in hints.into_iter().enumerate() {
            ui.interact(rect, ui.id().with(("mark", task.id, index)), Sense::hover())
                .on_hover_text(hint);
        }
    }
    response
}

/// The task the detail panel shows: the board's on Tasks, Review's on Review.
fn selected(studio: &Studio) -> Option<u64> {
    match studio.page {
        Page::Review => studio.review.selected,
        _ => studio.tasks.selected,
    }
}

/// Opens `id` in the detail panel of the page on screen.
fn select(studio: &mut Studio, id: Option<u64>) {
    match studio.page {
        Page::Review => studio.review.selected = id,
        _ => studio.tasks.selected = id,
    }
}
