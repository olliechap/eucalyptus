//! Agents: the fleet at work, connecting a harness, every tool call, and trying the tools.

use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use egui::{
    pos2, vec2, Align, Align2, Color32, Frame, Layout, Margin, Rect, Sense, Stroke, TextureOptions,
    Ui,
};
use mer_agent_surface::{AuditEntry, AuditLog, Outcome};
use mer_agents::{SERVER_ARGS, SERVER_PROGRAM};

use crate::icons::{self, Icon};
use crate::project::{HarnessStatus, Project};
use crate::shell::{self, harness_name};
use crate::studio::{Command, Studio};
use crate::theme::{self, radius, size, Palette};
use crate::widgets::{self, Tone};

/// How many of the newest audit lines the fleet panel reads.
pub const FLEET_WINDOW: usize = 5000;

/// A client counts as working when its last tool call is this recent.
pub const WORKING_MS: u64 = 10 * 60 * 1000;

/// A harness counts as active when its last tool call is this recent.
const ACTIVE_MS: u64 = 24 * 60 * 60 * 1000;

/// Fleet rows shown before "Show all".
const FLEET_ROWS: usize = 12;

/// Height of one activity row, and of the activity list.
const ROW: f32 = 32.0;
const LOG_HEIGHT: f32 = 440.0;

const DRIVE_LATER: &str = "Agents cannot drive the open studio yet. That needs the editor.drive permission, which is reserved.";
const STOP_LATER: &str =
    "Stopping a run needs agent-orchestration's kill switch, which arrives in P5.";
const PAUSE_LATER: &str = "Pausing every agent needs agent-orchestration's kill switch (the agents.paused setting) to be enforced, which arrives in P5.";
const COST_LATER: &str =
    "Cost per run needs agent-orchestration's run budgets and harness reports, in P5.";

#[derive(Default)]
pub struct State {
    /// The tool open in the detail panel.
    pub tool: Option<&'static str>,
    args: String,
    result: Option<Result<(String, Vec<egui::TextureHandle>), String>>,
    /// Activity filters: a client, a tool, an outcome.
    client: Option<String>,
    tool_filter: Option<String>,
    outcome: Option<Outcome>,
    /// Indices into the loaded activity that pass the filters, newest first, and what they
    /// were worked out from.
    shown: Vec<usize>,
    shown_key: Option<FilterKey>,
    /// Clients and tools in the loaded activity, with their call counts, for the filter menus.
    choices: (Tally, Tally),
    pub fleet: Fleet,
    fleet_all: bool,
}

/// Names with their call counts, most first.
type Tally = Vec<(String, usize)>;

/// What the cached activity rows depend on.
#[derive(Clone, Debug, PartialEq)]
struct FilterKey {
    lines: usize,
    newest: u64,
    client: Option<String>,
    tool: Option<String>,
    outcome: Option<Outcome>,
}

/// The fleet: one row per client in the newest [`FLEET_WINDOW`] audit lines, read in the
/// background so a long history never holds up a frame.
#[derive(Default)]
pub struct Fleet {
    pub rows: Vec<ClientRow>,
    /// How many audit lines the rows come from.
    pub lines: usize,
    pending: Option<Receiver<(Vec<ClientRow>, usize)>>,
    /// The newest call and total the last read saw, so it reads again only after a change.
    mark: Option<(u64, usize)>,
    last: Option<Instant>,
}

/// One client in the audit log: what it did lately and how it went.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClientRow {
    pub client: String,
    pub calls: usize,
    pub errors: usize,
    pub denied: usize,
    pub last_at: u64,
    pub last_tool: String,
    /// The task its last call named, when it named one.
    pub last_task: Option<u64>,
    pub last_error: Option<String>,
    /// Task ids its `tasks_*` calls named, newest first, each once.
    pub tasks: Vec<u64>,
}

/// The task a `tasks_*` call worked on, from its `id` argument.
pub fn task_of(entry: &AuditEntry) -> Option<u64> {
    if !entry.tool.starts_with("tasks_") {
        return None;
    }
    entry.args.get("id").and_then(|id| id.as_u64())
}

/// Sums `entries` (oldest first) by client, newest client first. The studio's own calls are
/// left out.
pub fn fleet(entries: &[AuditEntry]) -> Vec<ClientRow> {
    let mut rows: BTreeMap<&str, ClientRow> = BTreeMap::new();
    for entry in entries.iter().rev() {
        if entry.client == "studio" {
            continue;
        }
        let row = rows
            .entry(entry.client.as_str())
            .or_insert_with(|| ClientRow {
                client: entry.client.clone(),
                last_at: entry.at_ms,
                last_tool: entry.tool.clone(),
                last_task: task_of(entry),
                ..ClientRow::default()
            });
        row.calls += 1;
        match entry.outcome {
            Outcome::Ok => {}
            Outcome::Error => row.errors += 1,
            Outcome::Denied => row.denied += 1,
        }
        if entry.outcome != Outcome::Ok && row.last_error.is_none() {
            row.last_error =
                Some(entry.error.clone().unwrap_or_else(|| {
                    format!("{} was {}", entry.tool, outcome_word(entry.outcome))
                }));
        }
        if let Some(id) = task_of(entry) {
            if !row.tasks.contains(&id) && row.tasks.len() < 20 {
                row.tasks.push(id);
            }
        }
    }
    let mut rows: Vec<ClientRow> = rows.into_values().collect();
    rows.sort_by(|a, b| b.last_at.cmp(&a.last_at).then(a.client.cmp(&b.client)));
    rows
}

fn outcome_word(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Ok => "ok",
        Outcome::Error => "error",
        Outcome::Denied => "denied",
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// Rereads the fleet in the background when the audit log has moved on: at most every 3
/// seconds on the Agents page, every 10 elsewhere.
pub fn refresh_fleet(studio: &mut Studio, eager: bool) {
    let state = &mut studio.agents.fleet;
    if let Some(receiver) = &state.pending {
        match receiver.try_recv() {
            Ok((rows, lines)) => {
                state.rows = rows;
                state.lines = lines;
                state.pending = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => state.pending = None,
        }
    }
    let project = &studio.project;
    let mark = (
        project.activity.last().map_or(0, |entry| entry.at_ms),
        project.activity_total,
    );
    let every = Duration::from_secs(if eager { 3 } else { 10 });
    if state.mark == Some(mark) || state.last.is_some_and(|last| last.elapsed() < every) {
        return;
    }
    state.mark = Some(mark);
    state.last = Some(Instant::now());
    let audit = AuditLog::for_project(&project.root);
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let entries = audit.tail(FLEET_WINDOW);
        let _ = send.send((fleet(&entries), entries.len()));
    });
    state.pending = Some(receive);
}

/// A client working now: its newest call and the task it is on.
#[derive(Clone, Debug, PartialEq)]
pub struct Working {
    pub client: String,
    pub at_ms: u64,
    pub tool: String,
    pub task: Option<u64>,
}

/// Clients whose last call is under [`WORKING_MS`] old, newest first, from the fleet and the
/// loaded activity.
pub fn working(studio: &Studio) -> Vec<Working> {
    let now = now_ms();
    let mut rows = studio.agents.fleet.rows.clone();
    // The loaded activity can be newer than the last fleet read.
    for row in fleet(&studio.project.activity) {
        match rows.iter_mut().find(|known| known.client == row.client) {
            Some(known) if known.last_at >= row.last_at => {}
            Some(known) => *known = row,
            None => rows.push(row),
        }
    }
    let mut working: Vec<Working> = rows
        .into_iter()
        .filter(|row| now.saturating_sub(row.last_at) < WORKING_MS)
        .map(|row| Working {
            task: row.last_task.or(row.tasks.first().copied()),
            client: row.client,
            at_ms: row.last_at,
            tool: row.last_tool,
        })
        .collect();
    working.sort_by_key(|item| std::cmp::Reverse(item.at_ms));
    working
}

/// The sidebar footer while agents work: up to four stacked dots, "3 agents working", and on
/// hover each agent with its task and last call. A click opens the Agents page.
pub fn working_now(ui: &mut Ui, studio: &mut Studio, working: &[Working], collapsed: bool) {
    let p = studio.palette;
    let height = if collapsed { 34.0 } else { 48.0 };
    let (rect, response) = widgets::row(ui, height, false);
    let dots = working.len().min(4);
    for index in (0..dots).rev() {
        let center = pos2(rect.left() + 18.0 + index as f32 * 7.0, rect.center().y);
        ui.painter().circle_filled(center, 5.5, p.sidebar);
        ui.painter().circle_filled(
            center,
            4.0,
            p.accent.gamma_multiply(1.0 - index as f32 * 0.18),
        );
    }
    let first = pos2(rect.left() + 18.0, rect.center().y);
    ui.painter()
        .circle_stroke(first, 7.5, Stroke::new(1.5, p.accent.gamma_multiply(0.35)));
    let title = match working {
        [one] => format!("{} working", harness_name(&one.client)),
        _ => format!("{} agents working", working.len()),
    };
    let names: Vec<String> = working
        .iter()
        .take(2)
        .map(|item| harness_name(&item.client))
        .collect();
    let detail = match working.len() {
        1 => format!("Last tool call {}", widgets::ago(working[0].at_ms)),
        2 => names.join(" and "),
        more => format!("{}, {} and {} more", names[0], names[1], more - 2),
    };
    if !collapsed {
        let left = rect.left() + 26.0 + dots as f32 * 7.0;
        let width = rect.right() - left - 6.0;
        widgets::paint_truncated_centered(
            ui.painter(),
            pos2(left, rect.center().y - 8.0),
            &title,
            theme::strong(size::SMALL + 0.5),
            p.text,
            width,
        );
        widgets::paint_truncated_centered(
            ui.painter(),
            pos2(left, rect.center().y + 9.0),
            &detail,
            theme::body(size::TINY),
            p.text3,
            width,
        );
    }
    let mut hover = format!("{title} in the last {} minutes:", WORKING_MS / 60_000);
    for item in working.iter().take(12) {
        let task = match item.task {
            Some(id) => match studio.project.task(id) {
                Some(task) => format!("#{id} {}", task.title),
                None => format!("#{id}"),
            },
            None => "no task named".to_string(),
        };
        hover.push_str(&format!(
            "\n{} · {task} · {} {}",
            harness_name(&item.client),
            item.tool,
            widgets::ago(item.at_ms)
        ));
    }
    if working.len() > 12 {
        hover.push_str(&format!(
            "\nand {} more on the Agents page",
            working.len() - 12
        ));
    }
    if response.on_hover_text(hover).clicked() {
        studio.run(Command::Go(crate::studio::Page::Agents));
    }
}

/// How a harness stands, in the same words wherever the studio shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct HarnessState {
    pub label: &'static str,
    /// A short line under the label.
    pub detail: String,
    pub tone: StateTone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateTone {
    /// Working or ready to work.
    Good,
    /// Needs a step from the person.
    Attention,
    Muted,
}

impl StateTone {
    pub fn color(self, p: &Palette) -> Color32 {
        match self {
            StateTone::Good => p.accent,
            StateTone::Attention => p.review,
            StateTone::Muted => p.text3,
        }
    }
}

/// The newest call a client made, from the fleet when it has been read, else the loaded
/// activity.
pub fn last_seen(studio: &Studio, client: &str) -> Option<u64> {
    let fleet = studio
        .agents
        .fleet
        .rows
        .iter()
        .find(|row| row.client == client)
        .map(|row| row.last_at);
    let loaded = studio
        .project
        .activity
        .iter()
        .rev()
        .find(|entry| entry.client == client)
        .map(|entry| entry.at_ms);
    fleet.max(loaded)
}

/// How `status` stands. Activity beats config: a harness that called a tool in the last day
/// is active even when its config is somewhere the studio does not look. `last_seen` is its
/// newest call ([`last_seen`]).
pub fn harness_state(
    status: &HarnessStatus,
    last_seen: Option<u64>,
    server_built: bool,
) -> HarnessState {
    let harness = status.harness;
    if let Some(at) = last_seen.filter(|at| now_ms().saturating_sub(*at) < ACTIVE_MS) {
        let detail = if status.configured {
            format!("Last tool call {}", widgets::ago(at))
        } else {
            format!("Set up outside this project · {}", widgets::ago(at))
        };
        return HarnessState {
            label: "Active",
            detail,
            tone: StateTone::Good,
        };
    }
    let installed = status.installed.is_some() || harness.program.is_none();
    match (status.configured, installed) {
        (true, true) if server_built => HarnessState {
            label: "Ready",
            detail: format!("Set up in {}", harness.config_file),
            tone: StateTone::Good,
        },
        (true, true) => HarnessState {
            label: "Set up",
            detail: "The server builds on first run".into(),
            tone: StateTone::Good,
        },
        (true, false) => HarnessState {
            label: "Not installed",
            detail: format!(
                "Set up, but `{}` is not on PATH",
                harness.program.unwrap_or("")
            ),
            tone: StateTone::Muted,
        },
        (false, true) => HarnessState {
            label: "Needs setup",
            detail: format!("Add the server to {}", harness.config_file),
            tone: StateTone::Attention,
        },
        (false, false) => HarnessState {
            label: "Not set up",
            detail: format!("Add the server to {}", harness.config_file),
            tone: StateTone::Muted,
        },
    }
}

/// [`harness_state`] for a harness, with its newest call looked up. Home's Agents card can use
/// this to say the same as the Agents page.
pub fn state_of(studio: &Studio, status: &HarnessStatus) -> HarnessState {
    harness_state(
        status,
        last_seen(studio, status.harness.id),
        studio.project.server_built,
    )
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    refresh_fleet(studio, true);
    shell::header(
        ui,
        "Agents",
        "Agents reach the engine through its MCP server. The engine itself never runs a model.",
        |ui| {
            if widgets::icon_button(ui, Icon::Refresh, "Look again").clicked() {
                studio.project.reload_harnesses();
                studio.agents.fleet.mark = None;
                studio.agents.fleet.last = None;
            }
        },
    );
    egui::ScrollArea::vertical()
        .id_salt("agents-page")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            Frame::new()
                .inner_margin(Margin {
                    left: 28,
                    right: 28,
                    top: 0,
                    bottom: 32,
                })
                .show(ui, |ui| {
                    let seen = !studio.agents.fleet.rows.is_empty()
                        || !studio.project.agents_seen().is_empty();
                    if seen {
                        fleet_panel(ui, studio);
                        ui.add_space(28.0);
                    }
                    connect(ui, studio);
                    ui.add_space(28.0);
                    activity(ui, studio);
                    ui.add_space(28.0);
                    tools(ui, studio);
                });
        });
}

/// One row per client: what it is on, its last call, failures, and controls that arrive with
/// the kill switch.
fn fleet_panel(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let now = now_ms();
    let rows = if studio.agents.fleet.rows.is_empty() {
        fleet(&studio.project.activity)
    } else {
        studio.agents.fleet.rows.clone()
    };
    let lines = if studio.agents.fleet.rows.is_empty() {
        studio.project.activity.len()
    } else {
        studio.agents.fleet.lines
    };
    let busy = rows
        .iter()
        .filter(|row| now.saturating_sub(row.last_at) < WORKING_MS)
        .count();
    ui.horizontal(|ui| {
        widgets::section(ui, "FLEET");
        widgets::text(
            ui,
            &format!(
                "{} {} in the last {} tool calls · {busy} working now",
                rows.len(),
                if rows.len() == 1 { "client" } else { "clients" },
                thousands(lines)
            ),
            size::TINY,
            p.text3,
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            shell::soon(
                ui,
                Tone::Secondary,
                Some(Icon::Pause),
                "Pause all agents",
                PAUSE_LATER,
            );
        });
    });
    ui.add_space(6.0);
    let open_tasks = open_tasks_by_client(&studio.project);
    let name_width = rows
        .iter()
        .map(|row| {
            ui.painter()
                .layout_no_wrap(
                    harness_name(&row.client),
                    theme::strong(size::SMALL + 0.5),
                    p.text,
                )
                .size()
                .x
        })
        .fold(90.0f32, f32::max)
        .min(230.0)
        + 28.0;
    let shown = if studio.agents.fleet_all {
        rows.len()
    } else {
        rows.len().min(FLEET_ROWS)
    };
    let mut open = None;
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        let width = ui.available_width();
        // Columns: name, task (flex), last call, failures, cost, stop.
        let fixed = [name_width, 190.0, 86.0, 64.0, 70.0];
        // In a narrow window the fixed columns give way so the task keeps 120 px and the row
        // stays inside the card.
        let scale = ((width - 120.0) / fixed.iter().sum::<f32>()).min(1.0);
        let [name_w, last_w, fail_w, cost_w, stop_w] = fixed.map(|w| w * scale);
        let task_w = width - name_w - last_w - fail_w - cost_w - stop_w;
        let columns = [name_w, task_w, last_w, fail_w, cost_w, stop_w];
        let (head, _) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
        let mut x = head.left();
        for (label, w) in ["Client", "Working on", "Last call", "Failed", "Cost", ""]
            .iter()
            .zip(columns)
        {
            ui.painter().text(
                pos2(
                    x + if *label == "Client" { 22.0 } else { 0.0 },
                    head.center().y,
                ),
                Align2::LEFT_CENTER,
                label,
                theme::strong(size::TINY),
                p.text3,
            );
            x += w;
        }
        for row in rows.iter().take(shown) {
            widgets::divider(ui);
            let (rect, response) = ui.allocate_exact_size(vec2(width, 40.0), Sense::click());
            if response.hovered() {
                ui.painter().rect_filled(rect, radius::CONTROL, p.hover);
            }
            let age = now.saturating_sub(row.last_at);
            let busy = age < WORKING_MS;
            let mut x = rect.left();
            let dot = pos2(x + 9.0, rect.center().y);
            ui.painter().circle_filled(
                dot,
                3.5,
                if busy {
                    p.accent
                } else {
                    p.text3.gamma_multiply(0.6)
                },
            );
            if busy {
                ui.painter().circle_stroke(
                    dot,
                    6.5,
                    Stroke::new(1.2, p.accent.gamma_multiply(0.35)),
                );
            }
            widgets::paint_truncated_centered(
                ui.painter(),
                pos2(x + 22.0, rect.center().y),
                &harness_name(&row.client),
                theme::strong(size::SMALL + 0.5),
                p.text,
                columns[0] - 30.0,
            );
            x += columns[0];
            let on = working_on(row, open_tasks.get(row.client.as_str()), &studio.project);
            let (task_text, task_color) = match &on {
                Some((id, title, more)) => (
                    if *more > 0 {
                        format!("#{id} {title}  +{more}")
                    } else {
                        format!("#{id} {title}")
                    },
                    p.text2,
                ),
                None => ("No task named".to_string(), p.text3),
            };
            widgets::paint_truncated_centered(
                ui.painter(),
                pos2(x, rect.center().y),
                &task_text,
                theme::body(size::SMALL + 0.5),
                task_color,
                columns[1] - 14.0,
            );
            x += columns[1];
            widgets::paint_truncated_centered(
                ui.painter(),
                pos2(x, rect.center().y - 7.0),
                &row.last_tool,
                theme::mono(size::SMALL - 0.5),
                p.text,
                columns[2] - 12.0,
            );
            ui.painter().text(
                pos2(x, rect.center().y + 8.0),
                Align2::LEFT_CENTER,
                widgets::ago(row.last_at),
                theme::body(size::TINY),
                p.text3,
            );
            x += columns[2];
            let failed = row.errors + row.denied;
            ui.painter().text(
                pos2(x, rect.center().y),
                Align2::LEFT_CENTER,
                if failed == 0 {
                    "None".to_string()
                } else {
                    thousands(failed)
                },
                theme::body(size::SMALL + 0.5),
                if row.errors > 0 {
                    p.danger
                } else if row.denied > 0 {
                    p.review
                } else {
                    p.text3
                },
            );
            x += columns[3];
            ui.painter().text(
                pos2(x, rect.center().y),
                Align2::LEFT_CENTER,
                "P5",
                theme::body(size::TINY),
                p.text3,
            );
            let cost = Rect::from_min_size(pos2(x, rect.top()), vec2(columns[4], rect.height()));
            x += columns[4];
            let stop = Rect::from_center_size(
                pos2(x + columns[5] / 2.0, rect.center().y),
                vec2(columns[5] - 8.0, 28.0),
            );
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(stop));
            child.add_enabled_ui(false, |ui| {
                widgets::button(ui, Tone::Ghost, Some(Icon::Stop), "Stop")
                    .on_disabled_hover_text(STOP_LATER);
            });
            ui.interact(
                cost,
                ui.id().with(("fleet-cost", &row.client)),
                Sense::hover(),
            )
            .on_hover_text(COST_LATER);
            let mut hover = format!(
                "{} ({})\n{} calls · {} errors · {} denied",
                harness_name(&row.client),
                row.client,
                row.calls,
                row.errors,
                row.denied
            );
            if !row.tasks.is_empty() {
                let ids: Vec<String> = row
                    .tasks
                    .iter()
                    .take(8)
                    .map(|id| format!("#{id}"))
                    .collect();
                hover.push_str(&format!("\nTasks named lately: {}", ids.join(", ")));
            }
            if let Some(error) = &row.last_error {
                hover.push_str(&format!("\nLast failure: {error}"));
            }
            if on.is_some() {
                hover.push_str("\nClick to open its task.");
            }
            if response.on_hover_text(hover).clicked() {
                if let Some((id, _, _)) = on {
                    open = Some(id);
                }
            }
        }
    });
    if rows.len() > FLEET_ROWS {
        ui.add_space(4.0);
        let label = if studio.agents.fleet_all {
            "Show fewer".to_string()
        } else {
            format!("Show all {}", rows.len())
        };
        if widgets::button(ui, Tone::Ghost, None, &label).clicked() {
            studio.agents.fleet_all = !studio.agents.fleet_all;
        }
    }
    if let Some(id) = open {
        studio.run(Command::OpenTask(id));
    }
}

/// Open tasks whose current run or assignee names a client.
fn open_tasks_by_client(project: &Project) -> BTreeMap<&str, Vec<u64>> {
    let mut by_client: BTreeMap<&str, Vec<u64>> = BTreeMap::new();
    for task in project.tasks.iter().filter(|task| task.state.is_open()) {
        let running = task
            .runs
            .iter()
            .rev()
            .find(|run| run.ended_ms.is_none())
            .map(|run| run.harness.as_str());
        for client in running
            .into_iter()
            .chain(Some(task.meta.assignee.as_str()).filter(|assignee| !assignee.is_empty()))
        {
            let ids = by_client.entry(client).or_default();
            if !ids.contains(&task.id) {
                ids.push(task.id);
            }
        }
    }
    by_client
}

/// The task a client is on: one whose run or assignee names it, else the newest open task its
/// calls named. With the title and how many more there are.
fn working_on(
    row: &ClientRow,
    assigned: Option<&Vec<u64>>,
    project: &Project,
) -> Option<(u64, String, usize)> {
    // The task its last call named comes first, so this agrees with the sidebar footer.
    let open = |id: &u64| project.task(*id).is_some_and(|task| task.state.is_open());
    let mut ids: Vec<u64> = row.last_task.filter(open).into_iter().collect();
    for id in assigned.into_iter().flatten() {
        if !ids.contains(id) {
            ids.push(*id);
        }
    }
    for id in &row.tasks {
        if !ids.contains(id) && project.task(*id).is_some_and(|task| task.state.is_open()) {
            ids.push(*id);
        }
    }
    let first = *ids.first()?;
    let title = project.task(first).map_or_else(
        || "a task not on this board".to_string(),
        |task| task.title.clone(),
    );
    Some((first, title, ids.len() - 1))
}

/// `200000` reads as `200,000`.
pub fn thousands(count: usize) -> String {
    let digits = count.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn connect(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    widgets::section(ui, "CONNECT A HARNESS");
    ui.add_space(6.0);
    if !studio.project.server_built {
        Frame::new()
            .fill(p.review.gamma_multiply(0.12))
            .corner_radius(radius::CONTROL)
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                // The button is laid out first so the words wrap in what is left.
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let build = "cargo build --manifest-path engine/Cargo.toml -p mer_engine_mcp";
                    if widgets::button(ui, Tone::Secondary, Some(Icon::Copy), "Copy build command")
                        .on_hover_text(build)
                        .clicked()
                    {
                        studio.run(Command::Copy(build.into(), "the build command"));
                    }
                    ui.add_space(12.0);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::Vec2::splat(16.0), Sense::hover());
                        icons::paint(ui.painter(), rect, Icon::Info, p.review);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(
                                    "The engine server is not built yet, so the first start compiles it and takes a few minutes.",
                                )
                                .font(theme::body(size::SMALL + 0.5))
                                .color(p.text),
                            )
                            .wrap(),
                        );
                    });
                });
            });
        ui.add_space(10.0);
    }
    let root = studio.root().clone();
    let statuses = studio.project.harnesses.clone();
    let states: Vec<HarnessState> = statuses
        .iter()
        .map(|status| state_of(studio, status))
        .collect();
    let columns = if ui.available_width() > 900.0 { 3 } else { 2 };
    for (chunk, chunk_states) in statuses.chunks(columns).zip(states.chunks(columns)) {
        ui.columns(columns, |cols| {
            for ((col, status), state) in cols.iter_mut().zip(chunk).zip(chunk_states) {
                widgets::card(col, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_min_height(132.0);
                    let harness = status.harness;
                    ui.horizontal(|ui| {
                        widgets::strong(ui, harness.name, size::HEADING);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            widgets::pill(ui, state.label, state.tone.color(&p));
                        });
                    });
                    let config = if harness.ships_config && status.configured {
                        format!("{} ships with this project", harness.config_file)
                    } else if status.configured {
                        format!("Set up in {}", harness.config_file)
                    } else {
                        format!("Add the server to {}", harness.config_file)
                    };
                    let line = if state.label == "Active" || state.label == "Set up" {
                        state.detail.clone()
                    } else {
                        config
                    };
                    widgets::text(ui, &line, size::SMALL, p.text2);
                    if let Some(path) = &status.installed {
                        widgets::text(ui, &path.display().to_string(), size::TINY, p.text3);
                    }
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        let snippet = harness.config_snippet(&root);
                        if widgets::button(ui, Tone::Secondary, Some(Icon::Copy), "Copy setup")
                            .on_hover_text(&snippet)
                            .clicked()
                        {
                            studio.run(Command::Copy(snippet, "the setup"));
                        }
                        if let Some(program) = harness.program {
                            if status.ready_to_launch() {
                                if widgets::button(ui, Tone::Ghost, Some(Icon::Play), "Launch")
                                    .on_hover_text(format!(
                                        "Opens a terminal at the project with {} in it.",
                                        harness.name
                                    ))
                                    .clicked()
                                {
                                    studio.run(Command::Launch(harness, None));
                                }
                            } else {
                                let reason = if status.installed.is_none() {
                                    format!(
                                        "{} is not installed: `{program}` is not on PATH.",
                                        harness.name
                                    )
                                } else {
                                    format!(
                                        "Set up {} first: Copy setup gives the text for {}.",
                                        harness.name, harness.config_file
                                    )
                                };
                                shell::soon(ui, Tone::Ghost, Some(Icon::Play), "Launch", &reason);
                            }
                        }
                    });
                });
            }
        });
        ui.add_space(8.0);
    }
    // Clients that are not in the harness list but call the engine all the same.
    let others: Vec<String> = studio
        .agents
        .fleet
        .rows
        .iter()
        .map(|row| row.client.clone())
        .filter(|client| mer_agents::Harness::find(client).is_none())
        .collect();
    if !others.is_empty() {
        let shown: Vec<&str> = others.iter().take(6).map(String::as_str).collect();
        let more = others.len().saturating_sub(shown.len());
        let text = if more > 0 {
            format!(
                "Also calling the engine, set up outside this project: {} and {more} more. They are in the fleet above.",
                shown.join(", ")
            )
        } else {
            format!(
                "Also calling the engine, set up outside this project: {}.",
                shown.join(", ")
            )
        };
        widgets::paragraph(ui, &text, p.text3);
        ui.add_space(6.0);
    }
    ui.add_space(4.0);
    let server = format!("{SERVER_PROGRAM} {}", SERVER_ARGS.join(" "));
    widgets::text(
        ui,
        "Any other MCP client starts the server from the project folder with:",
        size::SMALL,
        p.text2,
    );
    ui.add_space(4.0);
    if widgets::code_line(ui, &server) {
        studio.run(Command::Copy(server.clone(), "the server command"));
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            widgets::strong(ui, "Let agents drive this studio", size::BODY);
            widgets::text(
                ui,
                "Agents could open pages and select things here while you watch.",
                size::SMALL,
                p.text3,
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            widgets::pill(ui, "Coming later", p.text3).on_hover_text(DRIVE_LATER);
        });
    });
}

/// Counts of each client and tool in `entries`, most first.
fn tallies(entries: &[AuditEntry]) -> (Tally, Tally) {
    let mut clients: BTreeMap<&str, usize> = BTreeMap::new();
    let mut tools: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in entries {
        *clients.entry(&entry.client).or_default() += 1;
        *tools.entry(&entry.tool).or_default() += 1;
    }
    let sorted = |map: BTreeMap<&str, usize>| {
        let mut list: Vec<(String, usize)> = map
            .into_iter()
            .map(|(name, n)| (name.to_string(), n))
            .collect();
        list.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        list
    };
    (sorted(clients), sorted(tools))
}

/// Indices of `entries` that pass the filters, newest first.
fn filtered(
    entries: &[AuditEntry],
    client: Option<&str>,
    tool: Option<&str>,
    outcome: Option<Outcome>,
) -> Vec<usize> {
    (0..entries.len())
        .rev()
        .filter(|index| {
            let entry = &entries[*index];
            client.is_none_or(|client| entry.client == client)
                && tool.is_none_or(|tool| entry.tool == tool)
                && outcome.is_none_or(|outcome| entry.outcome == outcome)
        })
        .collect()
}

fn activity(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let loaded = studio.project.activity.len();
    let total = studio.project.activity_total.max(loaded);
    ui.horizontal(|ui| {
        widgets::section(ui, "ACTIVITY");
        let line = if total > loaded {
            format!(
                "{} most recent of {} tool calls, from .eucalyptus/audit.jsonl",
                thousands(loaded),
                thousands(total)
            )
        } else {
            format!(
                "{} tool calls, from .eucalyptus/audit.jsonl",
                thousands(loaded)
            )
        };
        widgets::text(ui, &line, size::TINY, p.text3);
    });
    ui.add_space(6.0);
    if loaded == 0 {
        widgets::paragraph(
            ui,
            "No tool calls yet. Every call an agent makes, allowed or not, is listed here with its outcome.",
            p.text3,
        );
        return;
    }

    // Work out the rows again only when the activity or the filters change.
    let key = FilterKey {
        lines: loaded,
        newest: studio
            .project
            .activity
            .last()
            .map_or(0, |entry| entry.at_ms),
        client: studio.agents.client.clone(),
        tool: studio.agents.tool_filter.clone(),
        outcome: studio.agents.outcome,
    };
    if studio.agents.shown_key.as_ref() != Some(&key) {
        let entries = &studio.project.activity;
        studio.agents.shown = filtered(
            entries,
            key.client.as_deref(),
            key.tool.as_deref(),
            key.outcome,
        );
        studio.agents.choices = tallies(entries);
        studio.agents.shown_key = Some(key);
    }

    filters(ui, studio);
    ui.add_space(8.0);

    let name_width = studio
        .agents
        .choices
        .0
        .iter()
        .map(|(client, _)| {
            ui.painter()
                .layout_no_wrap(
                    harness_name(client),
                    theme::body(size::SMALL + 0.5),
                    p.text2,
                )
                .size()
                .x
        })
        .fold(70.0f32, f32::max)
        .min(240.0)
        + 12.0;
    let tool_width = studio
        .agents
        .choices
        .1
        .iter()
        .map(|(tool, _)| {
            ui.painter()
                .layout_no_wrap(tool.clone(), theme::mono(size::SMALL), p.text)
                .size()
                .x
        })
        .fold(80.0f32, f32::max)
        .min(220.0)
        + 14.0;
    let rows = studio.agents.shown.clone();
    let mut open = None;
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        if rows.is_empty() {
            widgets::text(
                ui,
                "No calls match these filters.",
                size::SMALL + 0.5,
                p.text3,
            );
            return;
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical()
            .id_salt("agents-activity")
            .max_height(LOG_HEIGHT)
            // Inside the page's own scroll area the list would shrink to its 64 px minimum.
            .min_scrolled_height((rows.len() as f32 * ROW).min(LOG_HEIGHT))
            .auto_shrink([false, true])
            .show_rows(ui, ROW, rows.len(), |ui, range| {
                for index in range {
                    let entry = &studio.project.activity[rows[index]];
                    if let Some(id) = activity_row(ui, studio, entry, name_width, tool_width) {
                        open = Some(id);
                    }
                }
            });
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let more = total.saturating_sub(loaded);
        if studio.project.activity_loading() {
            shell::soon(
                ui,
                Tone::Ghost,
                Some(Icon::Refresh),
                "Loading older calls",
                "Reading further back in the audit log.",
            );
        } else if more > 0 {
            let next = more.min(crate::project::ACTIVITY);
            if widgets::button(
                ui,
                Tone::Ghost,
                Some(Icon::Plus),
                &format!("Load {} older", thousands(next)),
            )
            .on_hover_text(format!(
                "{} older calls are in the audit log and its rolled segments.",
                thousands(more)
            ))
            .clicked()
            {
                studio.project.load_older_activity();
            }
        }
        let shown = rows.len();
        if shown != loaded {
            widgets::text(
                ui,
                &format!(
                    "{} of the {} loaded calls match",
                    thousands(shown),
                    thousands(loaded)
                ),
                size::TINY,
                p.text3,
            );
        }
    });
    if let Some(id) = open {
        studio.run(Command::OpenTask(id));
    }
}

/// The client, tool and outcome filters over the activity log.
fn filters(ui: &mut Ui, studio: &mut Studio) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let (clients, tools) = studio.agents.choices.clone();
        let client_label = studio
            .agents
            .client
            .as_deref()
            .map_or_else(|| "Every client".to_string(), harness_name);
        egui::ComboBox::from_id_salt("agents-client-filter")
            .selected_text(egui::RichText::new(client_label).font(theme::body(size::SMALL + 0.5)))
            .width(180.0)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(studio.agents.client.is_none(), "Every client")
                    .clicked()
                {
                    studio.agents.client = None;
                }
                for (client, count) in &clients {
                    let selected = studio.agents.client.as_deref() == Some(client);
                    if ui
                        .selectable_label(selected, format!("{} ({count})", harness_name(client)))
                        .clicked()
                    {
                        studio.agents.client = Some(client.clone());
                    }
                }
            });
        let tool_label = studio
            .agents
            .tool_filter
            .clone()
            .unwrap_or_else(|| "Every tool".to_string());
        egui::ComboBox::from_id_salt("agents-tool-filter")
            .selected_text(egui::RichText::new(tool_label).font(theme::body(size::SMALL + 0.5)))
            .width(180.0)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(studio.agents.tool_filter.is_none(), "Every tool")
                    .clicked()
                {
                    studio.agents.tool_filter = None;
                }
                for (tool, count) in &tools {
                    let selected = studio.agents.tool_filter.as_deref() == Some(tool);
                    if ui
                        .selectable_label(selected, format!("{tool} ({count})"))
                        .clicked()
                    {
                        studio.agents.tool_filter = Some(tool.clone());
                    }
                }
            });
        ui.add_space(4.0);
        for (label, value) in [
            ("All", None),
            ("Errors", Some(Outcome::Error)),
            ("Denied", Some(Outcome::Denied)),
            ("OK", Some(Outcome::Ok)),
        ] {
            if widgets::chip(ui, label, studio.agents.outcome == value).clicked() {
                studio.agents.outcome = value;
            }
        }
        let any = studio.agents.client.is_some()
            || studio.agents.tool_filter.is_some()
            || studio.agents.outcome.is_some();
        if any
            && widgets::button(ui, Tone::Ghost, None, "Clear")
                .on_hover_text("Show every call")
                .clicked()
        {
            studio.agents.client = None;
            studio.agents.tool_filter = None;
            studio.agents.outcome = None;
        }
    });
}

/// One call in the activity log. Returns its task when the row was clicked.
fn activity_row(
    ui: &mut Ui,
    studio: &Studio,
    entry: &AuditEntry,
    name_width: f32,
    tool_width: f32,
) -> Option<u64> {
    let p = studio.palette;
    let task = task_of(entry);
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), ROW),
        if task.is_some() {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if response.hovered() {
        ui.painter().rect_filled(rect, radius::CONTROL, p.hover);
    }
    let (label, color) = match entry.outcome {
        Outcome::Ok => ("ok", p.accent),
        Outcome::Error => ("error", p.danger),
        Outcome::Denied => ("denied", p.review),
    };
    let y = rect.center().y;
    let mut x = rect.left() + 6.0;
    ui.painter().circle_filled(pos2(x + 3.0, y), 3.0, color);
    x += 16.0;
    widgets::paint_truncated_centered(
        ui.painter(),
        pos2(x, y),
        &harness_name(&entry.client),
        theme::body(size::SMALL + 0.5),
        p.text2,
        name_width - 8.0,
    );
    x += name_width;
    widgets::paint_truncated_centered(
        ui.painter(),
        pos2(x, y),
        &entry.tool,
        theme::mono(size::SMALL),
        p.text,
        tool_width - 8.0,
    );
    x += tool_width;
    ui.painter().text(
        pos2(x, y),
        Align2::LEFT_CENTER,
        label,
        theme::body(size::SMALL),
        color,
    );
    x += 56.0;
    let right = rect.right() - 8.0;
    let ago = widgets::ago(entry.at_ms);
    let ago_rect = ui.painter().text(
        pos2(right, y),
        Align2::RIGHT_CENTER,
        &ago,
        theme::body(size::SMALL),
        p.text3,
    );
    let ms = ui.painter().text(
        pos2(ago_rect.left() - 14.0, y),
        Align2::RIGHT_CENTER,
        format!("{:.1} ms", entry.duration_us as f64 / 1000.0),
        theme::body(size::SMALL),
        p.text3,
    );
    if let Some(id) = task {
        let title = studio
            .project
            .task(id)
            .map_or_else(|| format!("#{id}"), |task| format!("#{id} {}", task.title));
        widgets::paint_truncated_centered(
            ui.painter(),
            pos2(x, y),
            &title,
            theme::body(size::SMALL),
            p.text3,
            (ms.left() - 16.0 - x).max(0.0),
        );
    }
    let mut hover = format!("{} ({})", harness_name(&entry.client), entry.client);
    if let Some(id) = task {
        match studio.project.task(id) {
            Some(task) => hover.push_str(&format!("\nTask #{id}: {}", task.title)),
            None => hover.push_str(&format!("\nTask #{id}")),
        }
    }
    hover.push_str(&format!(
        "\n{} · {label} · {:.1} ms\n\n{}",
        entry.tool,
        entry.duration_us as f64 / 1000.0,
        serde_json::to_string_pretty(&entry.args).unwrap_or_default()
    ));
    if let Some(error) = &entry.error {
        hover.push_str(&format!("\n\n{error}"));
    }
    if task.is_some() {
        hover.push_str("\n\nClick to open the task.");
    }
    response
        .on_hover_text(egui::RichText::new(hover).font(theme::mono(size::TINY)))
        .clicked()
        .then_some(task)
        .flatten()
}

fn tools(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    ui.horizontal(|ui| {
        widgets::section(ui, "TOOLS");
        widgets::text(
            ui,
            &format!(
                "{} tools, the same ones every agent gets. Open one to try it.",
                studio.project.tools.len()
            ),
            size::TINY,
            p.text3,
        );
    });
    ui.add_space(6.0);
    let mut namespaces: Vec<&'static str> = studio
        .project
        .tools
        .iter()
        .map(|tool| tool.namespace())
        .collect();
    namespaces.dedup();
    let mut open = None;
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 1.0;
        for namespace in namespaces {
            ui.add_space(6.0);
            widgets::text(ui, namespace, size::TINY, p.text3);
            for tool in studio
                .project
                .tools
                .iter()
                .filter(|tool| tool.namespace() == namespace)
            {
                let selected = studio.agents.tool == Some(tool.name);
                let (rect, response) = widgets::row(ui, 30.0, selected);
                let mut row =
                    ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(10.0, 0.0))));
                row.horizontal_centered(|ui| {
                    ui.add_sized(
                        vec2(170.0, 18.0),
                        egui::Label::new(
                            egui::RichText::new(tool.name)
                                .font(theme::mono(size::SMALL))
                                .color(p.text),
                        )
                        .truncate(),
                    );
                    widgets::text(ui, tool.title, size::SMALL + 0.5, p.text2);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        widgets::text(ui, tool.permission.as_str(), size::TINY, p.text3);
                    });
                });
                if response.clicked() {
                    open = Some(tool.name);
                }
            }
        }
    });
    if let Some(name) = open {
        if studio.agents.tool != Some(name) {
            studio.agents.tool = Some(name);
            studio.agents.args = example_args(studio, name);
            studio.agents.result = None;
        }
    }
}

/// `{}` with each required field from the schema, so the form starts close to valid.
fn example_args(studio: &Studio, name: &str) -> String {
    let Some(tool) = studio.project.tools.iter().find(|tool| tool.name == name) else {
        return "{}".into();
    };
    let mut args = serde_json::Map::new();
    for field in tool.input["required"].as_array().into_iter().flatten() {
        let Some(field) = field.as_str() else {
            continue;
        };
        let schema = &tool.input["properties"][field];
        let example = match schema["type"].as_str() {
            Some("integer") | Some("number") => serde_json::json!(1),
            Some("boolean") => serde_json::json!(false),
            Some("object") => serde_json::json!({}),
            Some("array") => serde_json::json!([]),
            _ if field == "path" => serde_json::json!("engine/content/meshes/box.gltf"),
            _ => serde_json::json!(""),
        };
        args.insert(field.to_string(), example);
    }
    serde_json::to_string_pretty(&serde_json::Value::Object(args)).unwrap_or_else(|_| "{}".into())
}

pub fn detail(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let Some(tool) = studio
        .agents
        .tool
        .and_then(|name| studio.project.tools.iter().find(|tool| tool.name == name))
        .cloned()
    else {
        return;
    };
    if crate::pages::detail_header(ui, tool.title, tool.name) {
        studio.agents.tool = None;
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("agents-tool-detail")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            widgets::pill(ui, tool.permission.as_str(), p.text2);
            ui.add_space(8.0);
            widgets::paragraph(ui, tool.summary, p.text);
            ui.add_space(14.0);
            widgets::section(ui, "ARGUMENTS");
            ui.add_space(4.0);
            Frame::new()
                .fill(p.raised)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(radius::CONTROL)
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut studio.agents.args)
                            .code_editor()
                            .frame(Frame::NONE)
                            .desired_rows(4)
                            .desired_width(f32::INFINITY)
                            .font(theme::mono(12.5)),
                    );
                });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if widgets::button(ui, Tone::Primary, Some(Icon::Play), "Run").clicked() {
                    studio.agents.result = Some(run(ui.ctx(), studio, tool.name));
                }
                widgets::text(
                    ui,
                    "Runs as studio and is audited like any call.",
                    size::TINY,
                    p.text3,
                );
            });
            ui.add_space(12.0);
            match &studio.agents.result {
                Some(Ok((json, images))) => {
                    widgets::section(ui, "RESULT");
                    ui.add_space(4.0);
                    for texture in images {
                        let size = texture.size_vec2();
                        let scale = (ui.available_width() / size.x).min(1.0);
                        ui.image((texture.id(), size * scale));
                    }
                    code_block(ui, json);
                }
                Some(Err(error)) => {
                    widgets::section(ui, "ERROR");
                    ui.add_space(4.0);
                    widgets::paragraph(ui, error, p.danger);
                }
                None => {}
            }
            ui.add_space(14.0);
            widgets::section(ui, "INPUT SCHEMA");
            ui.add_space(4.0);
            code_block(
                ui,
                &serde_json::to_string_pretty(&tool.input).unwrap_or_default(),
            );
        });
}

fn run(
    ctx: &egui::Context,
    studio: &mut Studio,
    name: &str,
) -> Result<(String, Vec<egui::TextureHandle>), String> {
    let args: serde_json::Value = serde_json::from_str(&studio.agents.args)
        .map_err(|err| format!("The arguments are not JSON: {err}"))?;
    let output = studio.project.call_tool(name, &args)?;
    let images = output
        .images
        .iter()
        .enumerate()
        .filter_map(|(index, image)| {
            let decoded = mer_asset_pipeline::decode_png(&image.bytes).ok()?;
            Some(ctx.load_texture(
                format!("tool-result-{index}"),
                egui::ColorImage::from_rgba_unmultiplied(
                    [decoded.width as usize, decoded.height as usize],
                    &decoded.rgba,
                ),
                TextureOptions::LINEAR,
            ))
        })
        .collect();
    let json = serde_json::to_string_pretty(&output.value).unwrap_or_default();
    Ok((json, images))
}

fn code_block(ui: &mut Ui, text: &str) {
    let p = theme::palette(ui.ctx());
    Frame::new()
        .fill(p.raised)
        .corner_radius(radius::CONTROL)
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::Label::new(
                    egui::RichText::new(text)
                        .font(theme::mono(12.0))
                        .color(p.text2),
                )
                .wrap(),
            );
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(
        client: &str,
        tool: &str,
        args: serde_json::Value,
        outcome: Outcome,
        at: u64,
    ) -> AuditEntry {
        AuditEntry {
            at_ms: at,
            client: client.into(),
            tool: tool.into(),
            args,
            outcome,
            error: (outcome != Outcome::Ok).then(|| "no".into()),
            duration_us: 10,
        }
    }

    #[test]
    fn the_fleet_sums_each_client_newest_first() {
        let entries = vec![
            call("codex", "tasks_update", json!({"id": 3}), Outcome::Ok, 1),
            call("claude-code", "asset_list", json!({}), Outcome::Error, 2),
            call("studio", "tasks_list", json!({}), Outcome::Ok, 3),
            call(
                "codex",
                "tasks_update",
                json!({"id": 7}),
                Outcome::Denied,
                4,
            ),
            call("codex", "tasks_get", json!({"id": 3}), Outcome::Ok, 5),
        ];
        let rows = fleet(&entries);
        assert_eq!(rows.len(), 2, "the studio is not an agent");
        assert_eq!(rows[0].client, "codex");
        assert_eq!(rows[0].calls, 3);
        assert_eq!(rows[0].denied, 1);
        assert_eq!(rows[0].last_tool, "tasks_get");
        assert_eq!(rows[0].last_task, Some(3));
        assert_eq!(rows[0].tasks, [3, 7], "newest first, each once");
        assert_eq!(rows[1].errors, 1);
        assert_eq!(rows[1].last_error.as_deref(), Some("no"));
        assert_eq!(task_of(&entries[1]), None);
    }

    #[test]
    fn filters_keep_matching_calls_newest_first() {
        let entries = vec![
            call("codex", "tasks_update", json!({}), Outcome::Ok, 1),
            call("gemini", "asset_list", json!({}), Outcome::Error, 2),
            call("codex", "asset_list", json!({}), Outcome::Error, 3),
        ];
        assert_eq!(filtered(&entries, None, None, None), [2, 1, 0]);
        assert_eq!(filtered(&entries, Some("codex"), None, None), [2, 0]);
        assert_eq!(
            filtered(&entries, None, Some("asset_list"), Some(Outcome::Error)),
            [2, 1]
        );
        let (clients, tools) = tallies(&entries);
        assert_eq!(clients[0], ("codex".to_string(), 2));
        assert_eq!(tools[0], ("asset_list".to_string(), 2));
    }

    #[test]
    fn harness_state_puts_activity_before_config() {
        let harness = mer_agents::Harness::find("codex").unwrap();
        let status = HarnessStatus {
            harness,
            installed: None,
            configured: false,
        };
        assert_eq!(harness_state(&status, None, true).label, "Not set up");
        let active = harness_state(&status, Some(now_ms() - 60_000), false);
        assert_eq!(active.label, "Active");
        assert!(active.detail.starts_with("Set up outside this project"));
        let claude = HarnessStatus {
            harness: mer_agents::Harness::find("claude-code").unwrap(),
            installed: Some("/usr/bin/claude".into()),
            configured: true,
        };
        assert_eq!(harness_state(&claude, None, false).label, "Set up");
        assert_eq!(
            harness_state(&claude, None, false).detail,
            "The server builds on first run"
        );
        assert_eq!(harness_state(&claude, None, true).label, "Ready");
        let old = now_ms() - 3 * ACTIVE_MS;
        assert_eq!(harness_state(&claude, Some(old), true).label, "Ready");
    }

    #[test]
    fn counts_read_with_separators() {
        assert_eq!(thousands(7), "7");
        assert_eq!(thousands(300), "300");
        assert_eq!(thousands(200_000), "200,000");
        assert_eq!(thousands(1_234_567), "1,234,567");
    }
}
