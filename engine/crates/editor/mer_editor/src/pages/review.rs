//! Review: every task in review, grouped by what it was for and riskiest first, with a batch
//! approve for the tasks the person may approve and a spot check for the rest.

use egui::{pos2, vec2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use mer_agents::{Task, TaskChange, TaskState};

use crate::icons::{self, Icon};
use crate::pages::home::kind_label;
use crate::pages::tasks::model::{count, group, GroupBy, Standing};
use crate::shell;
use crate::studio::Studio;
use crate::theme::{self, radius, size};
use crate::widgets::{self, Tone};

const MERGE_LATER: &str =
    "Merging through the forge queue arrives with agent-orchestration's merge queue (P5)";

const HEADER_H: f32 = 66.0;
const ROW_H: f32 = 56.0;
const ROW_GAP: f32 = 4.0;

#[derive(Default)]
pub struct State {
    pub selected: Option<u64>,
    pub group_by: GroupBy,
    /// The group whose batch approve was clicked once.
    confirm: Option<String>,
    cache: Option<Cache>,
}

/// What the page derives from the tasks, rebuilt when they, the grouping or the person change.
struct Cache {
    key: (u64, GroupBy, String),
    groups: Vec<GroupInfo>,
    rows: Vec<Row>,
    /// Where each row starts, from the top of the list.
    tops: Vec<f32>,
    height: f32,
    total: usize,
    may_approve: usize,
    named: usize,
}

struct GroupInfo {
    name: String,
    ids: Vec<u64>,
    /// The tasks in it the person may approve.
    approvable: Vec<u64>,
    /// "3 need art-lead", for the rest.
    blocked: Vec<String>,
}

enum Row {
    Header(usize),
    Task(TaskRow),
}

struct TaskRow {
    id: u64,
    title: String,
    line: String,
    approvers: String,
    protected: bool,
    named: bool,
    failing: bool,
    refused: bool,
}

impl Cache {
    fn build(studio: &Studio, by: GroupBy) -> Self {
        let project = &studio.project;
        let person = project.person.trim();
        let tasks: Vec<&Task> = project
            .tasks
            .iter()
            .filter(|task| task.state == TaskState::Review)
            .collect();
        let standings: Vec<Standing> = tasks
            .iter()
            .map(|task| Standing::of(task, &project.people, &project.changes.files, person))
            .collect();
        let items: Vec<(&Task, &Standing)> = tasks.iter().copied().zip(&standings).collect();
        let index = |id: u64| tasks.iter().position(|task| task.id == id);
        let mut groups = Vec::new();
        let mut rows = Vec::new();
        for (number, found) in group(&items, by).into_iter().enumerate() {
            rows.push(Row::Header(number));
            let mut approvable = Vec::new();
            let mut blocked: Vec<(String, usize)> = Vec::new();
            for &id in &found.ids {
                let Some(at) = index(id) else { continue };
                let (task, standing) = (tasks[at], &standings[at]);
                match &standing.refused {
                    None => approvable.push(id),
                    Some(_) => {
                        let who = if standing.required.is_empty() {
                            "a named person".to_string()
                        } else {
                            standing.required.join(" or ")
                        };
                        match blocked.iter_mut().find(|(name, _)| *name == who) {
                            Some((_, n)) => *n += 1,
                            None => blocked.push((who, 1)),
                        }
                    }
                }
                rows.push(Row::Task(task_row(task, standing)));
            }
            groups.push(GroupInfo {
                name: found.name,
                ids: found.ids,
                approvable,
                blocked: blocked
                    .into_iter()
                    .map(|(who, n)| format!("{n} need {who}"))
                    .collect(),
            });
        }
        let mut tops = Vec::with_capacity(rows.len());
        let mut y = 0.0;
        for row in &rows {
            tops.push(y);
            y += match row {
                Row::Header(_) => HEADER_H,
                Row::Task(_) => ROW_H + ROW_GAP,
            };
        }
        Self {
            key: (project.generation, by, person.to_string()),
            total: tasks.len(),
            may_approve: standings.iter().filter(|s| s.refused.is_none()).count(),
            named: items
                .iter()
                .filter(|(task, standing)| standing.needs_named(task))
                .count(),
            groups,
            rows,
            tops,
            height: y,
        }
    }
}

fn task_row(task: &Task, standing: &Standing) -> TaskRow {
    let mut parts = vec![format!("#{}", task.id), kind_label(task.kind)];
    let files = task.meta.write_set.len().max(standing.touched.len());
    if files > 0 {
        parts.push(format!(
            "{files} {}",
            if files == 1 { "file" } else { "files" }
        ));
    }
    let checks = standing.checks_summary();
    if !checks.is_empty() {
        parts.push(format!("checks {checks}"));
    }
    parts.push(format!("waiting {}", widgets::ago(standing.waiting_since)));
    TaskRow {
        id: task.id,
        title: task.title.clone(),
        line: parts.join(" · "),
        approvers: standing.approvers(task),
        protected: standing.protected,
        named: standing.needs_named(task),
        failing: standing.failing > 0,
        refused: standing.refused.is_some(),
    }
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let key = (
        studio.project.generation,
        studio.review.group_by,
        studio.project.person.trim().to_string(),
    );
    if studio.review.cache.as_ref().map(|cache| &cache.key) != Some(&key) {
        studio.review.cache = Some(Cache::build(studio, studio.review.group_by));
    }
    let cache = studio.review.cache.take().expect("built above");
    let subtitle = if cache.total == 0 {
        "Tasks agents finished, grouped by what they were for, riskiest first.".to_string()
    } else {
        let mut parts = vec![format!("{} waiting", count(cache.total))];
        parts.push(format!("{} you may approve", count(cache.may_approve)));
        if cache.named > 0 {
            parts.push(format!("{} need a named person", count(cache.named)));
        }
        format!("{}. Riskiest first.", parts.join(" · "))
    };
    shell::header(ui, "Review", &subtitle, |ui| {
        shell::soon(
            ui,
            Tone::Secondary,
            Some(Icon::Branch),
            "Merge queue",
            MERGE_LATER,
        );
    });

    if cache.total == 0 {
        widgets::empty_state(
            ui,
            Icon::Review,
            "Nothing waiting for review",
            "When an agent finishes a task it moves it to In review. It shows up here, grouped by what it was for, with the riskiest first.",
        );
        studio.review.cache = Some(cache);
        return;
    }

    ui.horizontal(|ui| {
        ui.add_space(28.0);
        widgets::text(ui, "Group by", size::SMALL + 0.5, studio.palette.text2);
        let options: Vec<(GroupBy, &str)> = GroupBy::ALL
            .into_iter()
            .map(|by| (by, by.label()))
            .collect();
        if widgets::segmented(ui, &mut studio.review.group_by, &options) {
            studio.review.confirm = None;
        }
    });
    ui.add_space(10.0);

    list(ui, studio, &cache);
    studio.review.cache = Some(cache);
}

/// What a click on the list asked for.
enum Act {
    Select(u64),
    Confirm(String),
    Cancel,
    Approve(Vec<u64>),
    SpotCheck(usize),
}

fn list(ui: &mut Ui, studio: &mut Studio, cache: &Cache) {
    let mut act = None;
    egui::ScrollArea::vertical()
        .id_salt("review")
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            let width = ui.available_width() - 48.0;
            let origin = ui.max_rect().min + vec2(28.0, 0.0);
            ui.set_height(cache.height + 24.0);
            let first = cache
                .tops
                .partition_point(|top| *top + HEADER_H.max(ROW_H) < viewport.min.y);
            for (row, &top) in cache.rows.iter().zip(&cache.tops).skip(first) {
                if top > viewport.max.y {
                    break;
                }
                let at = origin + vec2(0.0, top);
                let found = match row {
                    Row::Header(index) => {
                        header(ui, studio, *index, &cache.groups[*index], at, width)
                    }
                    Row::Task(task) => task_line(ui, studio, task, at, width),
                };
                if found.is_some() {
                    act = found;
                }
            }
        });
    match act {
        Some(Act::Select(id)) => {
            let again = studio.review.selected == Some(id);
            studio.review.selected = if again { None } else { Some(id) };
        }
        Some(Act::Confirm(name)) => studio.review.confirm = Some(name),
        Some(Act::Cancel) => studio.review.confirm = None,
        Some(Act::Approve(ids)) => {
            studio.review.confirm = None;
            approve(studio, &ids);
        }
        Some(Act::SpotCheck(index)) => {
            let ids = &cache.groups[index].ids;
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.subsec_nanos() as usize);
            studio.review.selected = ids.get(nanos % ids.len().max(1)).copied();
        }
        None => {}
    }
}

/// Approves `ids` as the person at the studio.
fn approve(studio: &mut Studio, ids: &[u64]) {
    let note = format!(
        "Approved on Review with {} other {}.",
        ids.len().saturating_sub(1),
        if ids.len() == 2 { "task" } else { "tasks" }
    );
    let mut failed = 0;
    let mut first_error = None;
    for &id in ids {
        let change = TaskChange {
            state: Some(TaskState::Done),
            note: Some(if ids.len() == 1 {
                "Approved on Review.".to_string()
            } else {
                note.clone()
            }),
            ..TaskChange::default()
        };
        if let Err(err) = studio.project.update_task(id, change) {
            failed += 1;
            first_error.get_or_insert(err);
        }
    }
    let done = ids.len() - failed;
    if failed == 0 {
        studio.toast(format!(
            "Approved {done} {}",
            if done == 1 { "task" } else { "tasks" }
        ));
    } else {
        studio.toast_failure(format!(
            "Approved {done}; {failed} did not change. {}",
            first_error.unwrap_or_default()
        ));
    }
}

fn header(
    ui: &mut Ui,
    studio: &Studio,
    index: usize,
    group: &GroupInfo,
    at: egui::Pos2,
    width: f32,
) -> Option<Act> {
    let p = studio.palette;
    let rect = Rect::from_min_size(at + vec2(0.0, 14.0), vec2(width, HEADER_H - 20.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    let mut act = None;
    child.horizontal(|ui| {
        ui.set_min_height(rect.height());
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal(|ui| {
                widgets::strong(ui, &group.name, size::HEADING);
                widgets::text(ui, &count(group.ids.len()), size::SMALL, p.text3);
            });
            if !group.blocked.is_empty() {
                widgets::text(ui, &group.blocked.join(" · "), size::SMALL, p.text3);
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let confirming = studio.review.confirm.as_deref() == Some(group.name.as_str());
            let n = group.approvable.len();
            if confirming {
                if widgets::button(ui, Tone::Ghost, None, "Cancel").clicked() {
                    act = Some(Act::Cancel);
                }
                if widgets::button(ui, Tone::Primary, Some(Icon::Check), "Approve").clicked() {
                    act = Some(Act::Approve(group.approvable.clone()));
                }
                widgets::text(
                    ui,
                    &format!("Approve {n} as {}?", studio.person()),
                    size::SMALL + 0.5,
                    p.text,
                );
                return;
            }
            let spot = widgets::button(ui, Tone::Ghost, Some(Icon::Search), "Spot-check one")
                .on_hover_text("Opens one task of this group at random");
            if spot.clicked() {
                act = Some(Act::SpotCheck(index));
            }
            if n > 0
                && widgets::button(
                    ui,
                    Tone::Secondary,
                    Some(Icon::Check),
                    &format!("Approve {n}"),
                )
                .on_hover_text("Marks every task in this group you may approve as done")
                .clicked()
            {
                act = Some(Act::Confirm(group.name.clone()));
            }
        });
    });
    act
}

fn task_line(
    ui: &mut Ui,
    studio: &Studio,
    row: &TaskRow,
    at: egui::Pos2,
    width: f32,
) -> Option<Act> {
    let p = studio.palette;
    let rect = Rect::from_min_size(at, vec2(width, ROW_H));
    let response = ui
        .interact(rect, ui.id().with(("review-row", row.id)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let selected = studio.review.selected == Some(row.id);
    let painter = ui.painter();
    let stroke = if selected {
        Stroke::new(1.0, p.accent)
    } else if response.hovered() {
        Stroke::new(1.0, p.border_strong)
    } else {
        Stroke::new(1.0, p.border)
    };
    painter.rect(
        rect,
        radius::CONTROL + 2,
        p.surface,
        stroke,
        StrokeKind::Inside,
    );
    // A bar on the left in the colour of the risk.
    let bar = if row.named {
        p.review
    } else if row.failing {
        p.danger
    } else {
        p.border_strong
    };
    painter.rect_filled(
        Rect::from_min_size(rect.min + vec2(0.0, 10.0), vec2(3.0, ROW_H - 20.0)),
        radius::PILL,
        bar,
    );
    let right_w = (width * 0.3).clamp(120.0, 260.0);
    let text_w = width - right_w - 40.0;
    widgets::paint_truncated(
        painter,
        pos2(rect.left() + 16.0, rect.top() + 9.0),
        &row.title,
        theme::strong(size::BODY - 0.5),
        p.text,
        text_w,
    );
    widgets::paint_truncated(
        painter,
        pos2(rect.left() + 16.0, rect.top() + 31.0),
        &row.line,
        theme::body(size::SMALL),
        p.text3,
        text_w,
    );
    let mut x = rect.right() - 14.0;
    let y = rect.center().y;
    if row.failing {
        painter.circle_filled(pos2(x - 4.0, y), 4.0, p.danger);
        x -= 16.0;
    }
    if row.protected {
        icons::paint(
            painter,
            Rect::from_center_size(pos2(x - 6.0, y), Vec2::splat(14.0)),
            Icon::Lock,
            p.review,
        );
        x -= 20.0;
    }
    let who = if row.approvers.starts_with("Any ") {
        row.approvers.clone()
    } else {
        format!("Needs {}", row.approvers)
    };
    let galley = widgets::truncated(
        painter,
        &who,
        theme::body(size::SMALL),
        if row.refused { p.text3 } else { p.text2 },
        (x - (rect.left() + 16.0 + text_w) - 8.0).max(40.0),
    );
    painter.galley(
        pos2(x - galley.size().x, y - galley.size().y / 2.0),
        galley,
        p.text2,
    );
    let mut hint = String::new();
    if row.named {
        hint.push_str("Needs a named person. ");
    }
    if row.protected {
        hint.push_str("Touches a protected area. ");
    }
    if row.failing {
        hint.push_str("Has failing checks. ");
    }
    if row.refused {
        hint.push_str("You may not approve it.");
    }
    let response = if hint.is_empty() {
        response
    } else {
        response.on_hover_text(hint.trim())
    };
    response.clicked().then_some(Act::Select(row.id))
}
