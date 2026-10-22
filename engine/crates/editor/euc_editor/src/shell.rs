//! The window's frame: sidebar, detail panel, page area, the finder (Ctrl K) and toasts.

use egui::{
    pos2, vec2, Align, Align2, Color32, CursorIcon, Frame, Key, Layout, Margin, Panel, Rect, Sense,
    Stroke, StrokeKind, Ui, Vec2,
};

use euc_agents::TaskState;

use crate::icons::{self, Icon};
use crate::pages;
use crate::studio::{Command, Page, Studio};
use crate::theme::{self, radius, size};
use crate::widgets::{self, Tone};

const RAIL: f32 = 60.0;
const SIDEBAR: f32 = 252.0;
/// The detail's width until someone drags it, and what a double-click on the handle restores.
const DETAIL_DEFAULT: f32 = 360.0;
/// The detail does not go narrower than this unless the window itself is narrower.
const DETAIL_MIN: f32 = 280.0;

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    widgets::track_focus(ui.ctx());
    let keys = if studio.finder.open {
        finder_keys(ui.ctx())
    } else {
        FinderKeys::default()
    };
    // While the finder is open the page under it sees no pointer, so no tooltip from it can
    // stay up over the results. The finder gets the pointer back below.
    let pointer = studio
        .finder
        .open
        .then(|| ui.ctx().input_mut(|i| std::mem::take(&mut i.pointer)));
    let sidebar_frame = Frame::new()
        .fill(p.sidebar)
        .inner_margin(Margin::symmetric(10, 12));
    let mut open = studio.settings.sidebar_open;
    Panel::show_switched(
        ui,
        &mut open,
        Panel::left("rail")
            .resizable(false)
            .exact_size(RAIL)
            .frame(sidebar_frame),
        Panel::left("sidebar")
            .resizable(true)
            .default_size(SIDEBAR)
            .size_range(220.0..=340.0)
            .frame(sidebar_frame),
        |ui, expanded| sidebar(ui, studio, !expanded),
    );
    if open != studio.settings.sidebar_open {
        studio.run(Command::ToggleSidebar);
    }

    // The group exists only while this page has one detail. With none, there is no handle
    // and the page keeps the whole width.
    if pages::has_detail(studio) {
        let half_window = ui.ctx().viewport_rect().width() * 0.5;
        crate::resizable::show(
            ui,
            "shell.detail",
            crate::resizable::Orientation::Horizontal,
            &[
                crate::resizable::Panel::new("page"),
                crate::resizable::Panel::new("detail")
                    .default_size(crate::resizable::Size::Px(DETAIL_DEFAULT))
                    .min_size(crate::resizable::Size::Px(DETAIL_MIN))
                    .max_size(crate::resizable::Size::Px(half_window)),
            ],
            &[crate::resizable::Handle::new().with_handle(true)],
            |ui, rects| {
                fill(ui, rects[0], Frame::new().fill(p.canvas), |ui| {
                    pages::show(ui, studio);
                });
                fill(
                    ui,
                    rects[1],
                    Frame::new()
                        .fill(p.surface)
                        .inner_margin(Margin::symmetric(20, 16)),
                    |ui| {
                        // Long text wraps here; it never widens the panel past its edge.
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        ui.set_min_width(ui.available_width());
                        pages::detail(ui, studio);
                    },
                );
            },
        );
    } else {
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.canvas))
            .show(ui, |ui| pages::show(ui, studio));
    }

    if let Some(pointer) = pointer {
        ui.ctx().input_mut(|i| i.pointer = pointer);
    }
    crate::play::options_window(ui.ctx(), studio);
    finder(ui.ctx(), studio, keys);
    toasts(ui.ctx(), studio);
}

/// A panel rect with its own clip, filled by `frame`.
fn fill(ui: &mut Ui, rect: Rect, frame: Frame, add: impl FnOnce(&mut Ui)) {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(rect);
    frame.show(&mut child, |ui| {
        ui.expand_to_include_rect(ui.max_rect());
        add(ui);
    });
}

fn sidebar(ui: &mut Ui, studio: &mut Studio, collapsed: bool) {
    let p = studio.palette;
    ui.spacing_mut().item_spacing.y = 2.0;

    // Project header.
    ui.horizontal(|ui| {
        ui.set_min_height(36.0);
        let (tile, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
        ui.painter().rect_filled(tile, 9, p.accent_soft);
        icons::paint(
            ui.painter(),
            Rect::from_center_size(tile.center(), Vec2::splat(20.0)),
            Icon::Leaf,
            p.accent,
        );
        if !collapsed {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add_space(1.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&studio.project.name)
                            .font(theme::strong(size::BODY))
                            .color(p.text),
                    )
                    .truncate(),
                );
                game_switcher(ui, studio);
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::icon_button(ui, Icon::Sidebar, "Hide sidebar (Ctrl B)").clicked() {
                    studio.run(Command::ToggleSidebar);
                }
                if !studio.project.games.is_empty() {
                    crate::play::sidebar_button(ui, studio);
                }
            });
        }
    });
    if collapsed && widgets::icon_button(ui, Icon::Sidebar, "Show sidebar (Ctrl B)").clicked() {
        studio.run(Command::ToggleSidebar);
    }
    ui.add_space(if collapsed { 8.0 } else { 12.0 });

    // New task and search.
    if collapsed {
        if widgets::icon_button(ui, Icon::Plus, "New task (Ctrl N)").clicked() {
            studio.run(Command::NewTask);
        }
        if widgets::icon_button(ui, Icon::Search, "Search (Ctrl K)").clicked() {
            studio.finder.open = true;
        }
    } else {
        if action_row(ui, Icon::Plus, "New task", "Ctrl N", true).clicked() {
            studio.run(Command::NewTask);
        }
        if action_row(ui, Icon::Search, "Search", "Ctrl K", false).clicked() {
            studio.finder.open = true;
        }
    }
    ui.add_space(if collapsed { 8.0 } else { 14.0 });

    // Places, then open tasks, in what the footer leaves. Rows tighten in a short window, and
    // the places scroll when even that is not enough, so nothing runs under the footer.
    let room = (ui.available_height() - footer_height(collapsed)).max(0.0);
    let row = place_row(collapsed, room);
    egui::ScrollArea::vertical()
        .id_salt(if collapsed {
            "rail-places"
        } else {
            "sidebar-places"
        })
        .max_height(room)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            places(ui, studio, collapsed, row);
            if !collapsed {
                let left = room - ui.min_rect().height();
                open_tasks(ui, studio, left);
            }
        });

    // Footer: who is working, then settings.
    ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        if widgets::nav_item(
            ui,
            Icon::Settings,
            "Settings",
            studio.page == Page::Settings,
            None,
            collapsed,
        )
        .on_hover_text("Settings (Ctrl ,)")
        .clicked()
        {
            studio.run(Command::Go(Page::Settings));
        }
        ui.add_space(4.0);
        presence(ui, studio, collapsed);
    });
}

/// The height the sidebar footer takes: who is working, a gap and Settings.
fn footer_height(collapsed: bool) -> f32 {
    let presence = if collapsed { 34.0 } else { 48.0 };
    presence + 4.0 + 34.0 + 2.0 * 2.0 + 8.0
}

/// The height of the places at `row` per page, headings included.
fn places_height(collapsed: bool, row: f32) -> f32 {
    let pages = Page::MAIN.len() as f32;
    let headings = Page::SECTIONS
        .iter()
        .filter(|(heading, _)| !heading.is_empty())
        .count() as f32;
    pages * (row + 2.0) + headings * heading_height(collapsed, row)
}

/// A group heading's height: a divider on the rail, a gap and a label in the sidebar, with
/// less gap when rows are tight.
fn heading_height(collapsed: bool, row: f32) -> f32 {
    match (collapsed, row < 34.0) {
        (true, _) => 13.0,
        (false, false) => 34.0,
        (false, true) => 30.0,
    }
}

/// The tallest row, from 34 down to 25 points, at which every page fits in `room`. 25 keeps
/// all fourteen pages in a 1024x700 window.
fn place_row(collapsed: bool, room: f32) -> f32 {
    (25..=34)
        .rev()
        .map(|row| row as f32)
        .find(|row| places_height(collapsed, *row) <= room)
        .unwrap_or(25.0)
}

/// The sidebar's pages in their groups, with counts and phase badges.
fn places(ui: &mut Ui, studio: &mut Studio, collapsed: bool, row: f32) {
    let p = studio.palette;
    let [todo, running, review] = studio.project.open_counts();
    for (heading, pages) in Page::SECTIONS {
        if !heading.is_empty() {
            if collapsed {
                ui.add_space(4.0);
                widgets::divider(ui);
                ui.add_space(4.0);
            } else {
                // Painted at a fixed height, so the places measure what they draw.
                ui.add_space(heading_height(false, row) - 22.0);
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
                ui.painter().text(
                    pos2(rect.left() + 10.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    heading,
                    theme::strong(size::TINY),
                    p.text3,
                );
                ui.add_space(2.0);
            }
        }
        for &page in pages {
            let badge = match page {
                Page::Tasks if todo + running > 0 => Some(((todo + running).to_string(), p.text3)),
                Page::Review if review > 0 => Some((review.to_string(), p.review)),
                Page::Goldens => crate::pages::goldens::badge(studio).map(|n| (n, p.review)),
                Page::Changes if !studio.project.changes.files.is_empty() => {
                    Some((studio.project.changes.files.len().to_string(), p.text3))
                }
                _ => page.arrives().map(|phase| (phase.to_string(), p.text3)),
            };
            let response = widgets::nav_row(
                ui,
                page_icon(page),
                page.label(),
                studio.page == page,
                badge,
                collapsed,
                row,
            );
            let hint = match (page.shortcut(), page.arrives()) {
                (Some(digit), _) => format!("{} (Ctrl {digit})", page.label()),
                (None, Some(phase)) => format!("{}: mostly arrives in {phase}", page.label()),
                (None, None) => page.label().to_string(),
            };
            if response.on_hover_text(hint).clicked() {
                studio.run(Command::Go(page));
            }
        }
    }
}

/// Open tasks, newest first: as many as fit in `room`, then how many more there are.
fn open_tasks(ui: &mut Ui, studio: &mut Studio, room: f32) {
    let p = studio.palette;
    let mut open: Vec<_> = studio
        .project
        .tasks
        .iter()
        .filter(|task| task.state.is_open())
        .map(|task| (task.updated_ms, task.id, task.state, task.title.clone()))
        .collect();
    open.sort_by_key(|task| std::cmp::Reverse(task.0));
    // Heights as drawn below, each with the spacing egui puts after it.
    let gap = ui.spacing().item_spacing.y;
    let heading = 18.0 + 20.0 + 4.0 + 2.0 * gap;
    let row = 30.0 + gap;
    let more = 26.0 + gap;
    let total = open.len();
    let cap = total.min(8);
    let rows = |room: f32| ((room - heading) / row).floor().max(0.0) as usize;
    // Leave room for the "more" line when not every task is shown.
    let shown = if rows(room) >= cap && (cap == total || rows(room - more) >= cap) {
        cap
    } else {
        rows(room - more).min(cap)
    };
    if open.is_empty() || shown == 0 {
        return;
    }
    ui.add_space(18.0);
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        widgets::section(ui, "OPEN TASKS");
    });
    ui.add_space(4.0);
    for (_, id, state, title) in open.into_iter().take(shown) {
        let selected = studio.page == Page::Tasks && studio.tasks.selected == Some(id);
        let (rect, response) = widgets::row(ui, 30.0, selected);
        ui.painter().circle_filled(
            pos2(rect.left() + 18.0, rect.center().y),
            3.5,
            p.state(state),
        );
        widgets::paint_truncated_centered(
            ui.painter(),
            pos2(rect.left() + 32.0, rect.center().y),
            &title,
            theme::body(size::SMALL + 0.5),
            if selected { p.text } else { p.text2 },
            rect.width() - 38.0,
        );
        if response
            .on_hover_text(format!("#{id} {title}\n{}", state.label()))
            .clicked()
        {
            studio.run(Command::OpenTask(id));
        }
    }
    if total > shown {
        let (rect, response) = widgets::row(ui, 26.0, false);
        ui.painter().text(
            pos2(rect.left() + 32.0, rect.center().y),
            Align2::LEFT_CENTER,
            format!("{} more on the board", count(total - shown)),
            theme::body(size::SMALL),
            p.text3,
        );
        if response.clicked() {
            studio.run(Command::Go(Page::Tasks));
        }
    }
}

/// The game the studio shows, under the project name: a menu of the games and New game.
fn game_switcher(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let games = studio.project.games.clone();
    let current = studio.game().map(str::to_string);
    let label = match (games.len(), &current) {
        (0, _) | (_, None) => "Eucalyptus · no game yet".to_string(),
        (1, Some(game)) => format!("Eucalyptus · {game}"),
        (_, Some(game)) => format!("{game} · {} games", games.len()),
    };
    let mut picked = None;
    let mut new_game = false;
    // As wide as its words and the arrow, so the arrow sits beside the name.
    let width = ui
        .painter()
        .layout_no_wrap(label.clone(), theme::body(size::TINY), p.text3)
        .size()
        .x
        + 18.0;
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(0.0, 0.0);
        ui.spacing_mut().icon_width = 10.0;
        ui.spacing_mut().icon_spacing = 4.0;
        let visuals = &mut ui.visuals_mut().widgets;
        for state in [
            &mut visuals.inactive,
            &mut visuals.hovered,
            &mut visuals.open,
        ] {
            state.weak_bg_fill = Color32::TRANSPARENT;
            state.bg_stroke = Stroke::NONE;
            state.fg_stroke.color = p.text3;
        }
        visuals.hovered.fg_stroke.color = p.text;
        egui::ComboBox::from_id_salt("sidebar_game")
            .selected_text(
                egui::RichText::new(label)
                    .font(theme::body(size::TINY))
                    .color(p.text3),
            )
            .width(width.min(ui.available_width()))
            // Tall enough for every game and New game: a scrolling menu hides some.
            .height(40.0 * (games.len() + 1) as f32 + 24.0)
            .show_ui(ui, |ui| {
                ui.set_min_width(180.0);
                for name in &games {
                    if ui
                        .selectable_label(current.as_deref() == Some(name.as_str()), name)
                        .clicked()
                    {
                        picked = Some(name.clone());
                    }
                }
                if !games.is_empty() {
                    ui.separator();
                }
                if ui
                    .selectable_label(false, "New game...")
                    .on_hover_text(
                        "A few questions, then a game folder with its settings and modules",
                    )
                    .clicked()
                {
                    new_game = true;
                }
            })
            .response
            .on_hover_text("The game the studio shows: its settings, tasks and content");
    });
    if let Some(name) = picked {
        studio.run(Command::SetGame(name));
    }
    if new_game {
        studio.run(Command::NewGame);
    }
}

/// `18338` reads as `18,338`.
pub fn count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// A full-width row for New task and Search, with its shortcut.
fn action_row(ui: &mut Ui, icon: Icon, label: &str, keys: &str, strong: bool) -> egui::Response {
    let p = theme::palette(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, radius::CONTROL, p.hover);
    }
    if strong {
        ui.painter().rect_stroke(
            rect,
            radius::CONTROL,
            Stroke::new(1.0, p.border_strong),
            StrokeKind::Inside,
        );
    }
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(rect.left() + 18.0, rect.center().y), Vec2::splat(16.0)),
        icon,
        if strong { p.text } else { p.text2 },
    );
    ui.painter().text(
        pos2(rect.left() + 38.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        if strong {
            theme::strong(size::BODY)
        } else {
            theme::body(size::BODY)
        },
        if strong { p.text } else { p.text2 },
    );
    ui.painter().text(
        pos2(rect.right() - 10.0, rect.center().y),
        Align2::RIGHT_CENTER,
        keys,
        theme::body(size::TINY),
        p.text3,
    );
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// Who is working: every agent with a tool call in the last few minutes, as stacked dots, a
/// count and, on hover, each one with its task. Otherwise the agent seen last, or how to set
/// one up.
fn presence(ui: &mut Ui, studio: &mut Studio, collapsed: bool) {
    let p = studio.palette;
    pages::agents::refresh_fleet(studio, studio.page == Page::Agents);
    let working = pages::agents::working(studio);
    if !working.is_empty() {
        pages::agents::working_now(ui, studio, &working, collapsed);
        return;
    }
    let last = studio
        .agents
        .fleet
        .rows
        .first()
        .map(|row| (row.client.clone(), row.last_at))
        .into_iter()
        .chain(
            studio
                .project
                .agents_seen()
                .first()
                .map(|entry| (entry.client.clone(), entry.at_ms)),
        )
        .max_by_key(|(_, at)| *at)
        .map(|(client, at)| (client, widgets::ago(at), false));
    let (title, detail, color) = match &last {
        Some((client, fresh, active)) => (
            harness_name(client),
            format!("Last tool call {fresh}"),
            if *active { p.accent } else { p.text3 },
        ),
        None if studio
            .project
            .harnesses
            .iter()
            .any(|status| status.configured) =>
        {
            (
                "No agent yet".to_string(),
                "Claude Code is set up".to_string(),
                p.text3,
            )
        }
        None => (
            "No agent yet".to_string(),
            "Set one up in Agents".to_string(),
            p.text3,
        ),
    };
    let height = if collapsed { 34.0 } else { 48.0 };
    let (rect, response) = widgets::row(ui, height, false);
    let dot = pos2(rect.left() + 18.0, rect.center().y);
    ui.painter().circle_filled(dot, 4.0, color);
    if last.as_ref().is_some_and(|(_, _, active)| *active) {
        ui.painter()
            .circle_stroke(dot, 7.0, Stroke::new(1.5, color.gamma_multiply(0.35)));
    }
    if !collapsed {
        ui.painter().text(
            pos2(rect.left() + 34.0, rect.center().y - 8.0),
            Align2::LEFT_CENTER,
            &title,
            theme::strong(size::SMALL + 0.5),
            p.text,
        );
        ui.painter().text(
            pos2(rect.left() + 34.0, rect.center().y + 9.0),
            Align2::LEFT_CENTER,
            &detail,
            theme::body(size::TINY),
            p.text3,
        );
    }
    if response
        .on_hover_text(format!("{title}: {detail}"))
        .clicked()
    {
        studio.run(Command::Go(Page::Agents));
    }
}

/// `claude-code` reads as Claude Code.
pub fn harness_name(client: &str) -> String {
    euc_agents::Harness::find(client)
        .map(|harness| harness.name.to_string())
        .unwrap_or_else(|| client.to_string())
}

pub fn page_icon(page: Page) -> Icon {
    match page {
        Page::Home => Icon::Home,
        Page::Tasks => Icon::Tasks,
        Page::Review => Icon::Review,
        Page::Changes => Icon::Changes,
        Page::Agents => Icon::Agents,
        Page::Engine => Icon::Engine,
        Page::World => Icon::World,
        Page::Story => Icon::Book,
        Page::Content => Icon::Content,
        Page::Graphs => Icon::Branch,
        Page::Reports => Icon::Chart,
        Page::Goldens => Icon::Image,
        Page::Builds => Icon::Build,
        Page::Live => Icon::Signal,
        Page::Settings => Icon::Settings,
        Page::NewGame => Icon::Plus,
    }
}

/// A page's title row: title, a muted line under it, and actions on the right.
pub fn header(ui: &mut Ui, title: &str, subtitle: &str, actions: impl FnOnce(&mut Ui)) {
    let p = theme::palette(ui.ctx());
    Frame::new()
        .inner_margin(Margin {
            left: 28,
            right: 20,
            top: 18,
            bottom: 14,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(40.0);
                // Actions first, from the right, so the title takes what is left and truncates
                // instead of running under them in a narrow window.
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    actions(ui);
                    ui.add_space(16.0);
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(title)
                                    .font(theme::strong(size::TITLE))
                                    .color(p.text),
                            )
                            .truncate(),
                        );
                        if !subtitle.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(subtitle)
                                        .font(theme::body(size::SMALL + 0.5))
                                        .color(p.text2),
                                )
                                .truncate(),
                            );
                        }
                    });
                });
            });
        });
}

/// The kinds of result the finder lists, in the order it lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Actions,
    Tasks,
    Assets,
    Settings,
    Modules,
    Changes,
}

impl Group {
    const ALL: [Group; 6] = [
        Group::Actions,
        Group::Tasks,
        Group::Assets,
        Group::Settings,
        Group::Modules,
        Group::Changes,
    ];

    fn title(self) -> &'static str {
        match self {
            Group::Actions => "ACTIONS AND PAGES",
            Group::Tasks => "TASKS",
            Group::Assets => "ASSETS",
            Group::Settings => "SETTINGS",
            Group::Modules => "MODULES",
            Group::Changes => "CHANGED FILES",
        }
    }

    /// The page that lists every one of them.
    fn page(self) -> Option<Page> {
        match self {
            Group::Actions => None,
            Group::Tasks => Some(Page::Tasks),
            Group::Assets => Some(Page::Content),
            Group::Settings => Some(Page::Settings),
            Group::Modules => Some(Page::Engine),
            Group::Changes => Some(Page::Changes),
        }
    }

    /// How many results a group shows before "Show all". Actions and pages are few, so they
    /// all show.
    fn cap(self, query: &str) -> usize {
        match (self, query.trim().is_empty()) {
            (Group::Actions, _) => usize::MAX,
            (_, true) => 5,
            (_, false) => 8,
        }
    }
}

/// One result in the finder.
pub struct Found {
    icon: Icon,
    title: String,
    /// Shown on the right: "Go to", "Action", a module's group.
    kind: String,
    group: Group,
    command: Command,
    /// A task's state, drawn as a pill instead of the kind.
    state: Option<TaskState>,
    /// A path, cut in the middle so its file name shows.
    path: bool,
    /// `title` folded for matching (see [`fold`]).
    folded: String,
    /// Other words that find it, folded: its kind, keywords, a task's intent.
    extra: String,
    /// A task's id, for `#123`.
    task: Option<u64>,
}

impl Found {
    fn new(group: Group, icon: Icon, title: String, kind: &str, command: Command) -> Self {
        Self {
            icon,
            folded: fold(&title),
            extra: fold(kind),
            title,
            kind: kind.to_string(),
            group,
            command,
            state: None,
            path: false,
            task: None,
        }
    }

    /// More words that find it, ranked after words in its title.
    fn keywords(mut self, words: &str) -> Self {
        self.extra.push(' ');
        self.extra.push_str(&fold(words));
        self
    }

    /// How well it matches: 0 for its exact title, 1 when its title starts with the query, 2
    /// when every word is in its title, 3 when some are only in its keywords. `None` when a
    /// word is missing. A query of `#123` finds task 123 first.
    fn rank(&self, words: &[String], whole: &str, id: Option<u64>) -> Option<u8> {
        if id.is_some() && self.task == id {
            return Some(0);
        }
        let mut in_title = true;
        for word in words {
            if self.folded.contains(word.as_str()) {
                continue;
            }
            if self.extra.contains(word.as_str()) {
                in_title = false;
            } else {
                return None;
            }
        }
        Some(if self.folded == whole {
            0
        } else if self.folded.starts_with(whole) {
            1
        } else if in_title {
            2
        } else {
            3
        })
    }
}

/// Lowercase, with hyphens, underscores and spaces taken out, so "tier three" finds
/// "tier-three" and "buildout" finds "Build-out".
pub fn fold(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '-' | '_' | ' '))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Every word of `query` appears in `text`, ignoring case, hyphens, underscores and the spaces
/// between words.
pub fn matches(text: &str, query: &str) -> bool {
    if query.trim().is_empty() {
        return true;
    }
    let text = fold(text);
    query
        .split_whitespace()
        .all(|word| text.contains(fold(word).as_str()))
}

/// Everything the finder can find, newest tasks first. Built once per [`Project::generation`].
///
/// [`Project::generation`]: crate::project::Project::generation
fn index(studio: &Studio) -> Vec<Found> {
    let project = &studio.project;
    let mut all = vec![Found::new(
        Group::Actions,
        Icon::Plus,
        "New task".into(),
        "Action",
        Command::NewTask,
    )
    .keywords("create add file write")];
    all.push(
        Found::new(
            Group::Actions,
            Icon::Plus,
            "New game".into(),
            "Action",
            Command::NewGame,
        )
        .keywords("create start make project template 2d 3d camera players"),
    );
    for page in Page::MAIN.into_iter().chain([Page::Settings]) {
        all.push(
            Found::new(
                Group::Actions,
                page_icon(page),
                page.label().into(),
                "Go to",
                Command::Go(page),
            )
            .keywords(page_keywords(page)),
        );
    }
    all.extend([
        Found::new(
            Group::Actions,
            Icon::Sidebar,
            "Show or hide the sidebar".into(),
            "Action",
            Command::ToggleSidebar,
        )
        .keywords("sidebar panel rail collapse expand"),
        Found::new(
            Group::Actions,
            Icon::Contrast,
            "Switch light and dark".into(),
            "Action",
            Command::ToggleTheme,
        )
        .keywords("theme dark light mode appearance colours colors"),
        Found::new(
            Group::Actions,
            Icon::Refresh,
            "Refresh everything".into(),
            "Action",
            Command::Refresh,
        )
        .keywords("reload rescan look again f5"),
        Found::new(
            Group::Actions,
            Icon::Refresh,
            "Undo".into(),
            "Ctrl Z",
            Command::Undo,
        )
        .keywords("undo take back revert last change edit"),
        Found::new(
            Group::Actions,
            Icon::Refresh,
            "Redo".into(),
            "Ctrl Shift Z",
            Command::Redo,
        )
        .keywords("redo again ctrl y edit"),
        Found::new(
            Group::Actions,
            Icon::Changes,
            "Edit history".into(),
            "World",
            Command::ShowHistory,
        )
        .keywords("undo history transactions changes who when edits"),
        Found::new(
            Group::Actions,
            Icon::Layers,
            "Reset the World layout".into(),
            "Action",
            Command::Edit("layout.reset".into(), serde_json::json!({"page": "world"})),
        )
        .keywords("dock panels tabs layout reset restore default workspace"),
        Found::new(
            Group::Actions,
            Icon::Cursor,
            "Clear the selection".into(),
            "Action",
            Command::Edit("selection.clear".into(), serde_json::json!({})),
        )
        .keywords("deselect select none"),
        Found::new(
            Group::Actions,
            Icon::Play,
            "Play".into(),
            "Alt P",
            Command::Edit("pie.start".into(), serde_json::json!({})),
        )
        .keywords("play in editor pie run start launch test playtest game"),
        Found::new(
            Group::Actions,
            Icon::Engine,
            "Simulate".into(),
            "Play",
            Command::Edit(
                "pie.start".into(),
                serde_json::json!({"mode": "simulate_only"}),
            ),
        )
        .keywords("play simulate headless bot no window pie run"),
        Found::new(
            Group::Actions,
            Icon::Stop,
            "Stop Play".into(),
            "Shift F5",
            Command::Edit("pie.stop".into(), serde_json::json!({})),
        )
        .keywords("stop end quit close game pie"),
        Found::new(
            Group::Actions,
            Icon::Pause,
            "Pause Play".into(),
            "Play",
            Command::Edit("pie.pause".into(), serde_json::json!({})),
        )
        .keywords("pause freeze hold game pie"),
        Found::new(
            Group::Actions,
            Icon::Play,
            "Resume Play".into(),
            "Play",
            Command::Edit("pie.resume".into(), serde_json::json!({})),
        )
        .keywords("resume continue unpause game pie"),
        Found::new(
            Group::Actions,
            Icon::ChevronRight,
            "Step one tick".into(),
            "F10",
            Command::Edit("pie.step".into(), serde_json::json!({"ticks": 1})),
        )
        .keywords("step tick frame advance game pie"),
    ]);
    if project.games.len() > 1 {
        let current = studio.game();
        for game in project
            .games
            .iter()
            .filter(|game| Some(game.as_str()) != current)
        {
            all.push(
                Found::new(
                    Group::Actions,
                    Icon::Play,
                    format!("Show {game}"),
                    "Game",
                    Command::SetGame(game.clone()),
                )
                .keywords("switch game"),
            );
        }
    }
    let mut tasks: Vec<&euc_agents::Task> = project.tasks.iter().collect();
    // Open tasks first, newest first within each.
    tasks.sort_by_key(|task| std::cmp::Reverse((task.state.is_open(), task.updated_ms, task.id)));
    all.extend(tasks.into_iter().map(|task| {
        let intent: String = task.intent.chars().take(400).collect();
        let mut found = Found::new(
            Group::Tasks,
            Icon::Tasks,
            format!("#{} {}", task.id, task.title),
            "Task",
            Command::OpenTask(task.id),
        )
        .keywords(&intent);
        found.state = Some(task.state);
        found.task = Some(task.id);
        found
    }));
    all.extend(project.assets.iter().map(|asset| {
        let mut found = Found::new(
            Group::Assets,
            pages::content::kind_icon(asset.kind),
            asset.path.clone(),
            "Asset",
            Command::OpenAsset(asset.path.clone()),
        );
        found.path = true;
        found
    }));
    all.extend(project.settings.settings().map(|(module, setting)| {
        Found::new(
            Group::Settings,
            Icon::Settings,
            format!("{} ({})", setting.name, module.module),
            "Setting",
            Command::OpenSetting(setting.key.clone()),
        )
        .keywords(&setting.key)
    }));
    all.extend(project.modules.iter().map(|spec| {
        Found::new(
            Group::Modules,
            Icon::Engine,
            spec.title.clone(),
            &spec.group,
            Command::OpenModule(spec.name.clone()),
        )
        .keywords(&format!("module {}", spec.name))
    }));
    all.extend(project.changes.files.iter().map(|file| {
        let mut found = Found::new(
            Group::Changes,
            Icon::Changes,
            file.path.clone(),
            file.status().word(),
            Command::OpenChange(file.path.clone()),
        )
        .keywords("changed");
        found.path = true;
        found
    }));
    all
}

/// Words that find a page beyond its name.
fn page_keywords(page: Page) -> &'static str {
    match page {
        Page::Home => "start overview composer",
        Page::Tasks => "board todo kanban",
        Page::Review => "approve approvals sign off",
        Page::Changes => "diff git commit files",
        Page::Agents => "harness claude codex mcp tools activity",
        Page::Engine => "modules specs crates",
        Page::World => "level map scene viewport",
        Page::Story => "narrative missions dialogue chapters",
        Page::Content => "assets files art audio images meshes",
        Page::Graphs => "nodes material shader animation blend state machine script visual",
        Page::Reports => "soak gates validators nightly",
        Page::Goldens => "golden screenshots images approve proposals flip heatmap verify",
        Page::Builds => "package ship platforms",
        Page::Live => "liveops environments regions",
        Page::Settings => "preferences options config shortcuts keyboard",
        Page::NewGame => "create start template 2d 3d",
    }
}

/// A line of the finder's results.
#[derive(Clone, Debug, PartialEq)]
enum Line {
    /// A group's title, with how many of its matches show.
    Header {
        group: Group,
        shown: usize,
        total: usize,
    },
    /// An index into the finder's items.
    Item(usize),
    /// Opens the group's page with the query as its filter.
    More { group: Group, total: usize },
}

impl Line {
    fn height(&self) -> f32 {
        match self {
            Line::Header { .. } => 28.0,
            Line::Item(_) => 36.0,
            Line::More { .. } => 30.0,
        }
    }

    fn selectable(&self) -> bool {
        !matches!(self, Line::Header { .. })
    }
}

/// The finder's lines for `query`: each group's best matches under its title, with "Show all"
/// when some are left out. An empty query lists actions, pages and the newest tasks.
fn search(items: &[Found], query: &str) -> Vec<Line> {
    let words: Vec<String> = query
        .split_whitespace()
        .map(fold)
        .filter(|word| !word.is_empty())
        .collect();
    let whole = fold(query);
    let id = query
        .trim()
        .strip_prefix('#')
        .and_then(|digits| digits.parse::<u64>().ok());
    let mut ranked: Vec<Vec<(u8, usize)>> = vec![Vec::new(); Group::ALL.len()];
    let empty = words.is_empty();
    for (index, item) in items.iter().enumerate() {
        if empty && !matches!(item.group, Group::Actions | Group::Tasks) {
            continue;
        }
        if let Some(rank) = item.rank(&words, &whole, id) {
            ranked[item.group as usize].push((rank, index));
        }
    }
    let mut lines = Vec::new();
    for group in Group::ALL {
        let found = &mut ranked[group as usize];
        if found.is_empty() {
            continue;
        }
        // Stable, so equal ranks keep the index's order: newest tasks first.
        found.sort_by_key(|(rank, _)| *rank);
        let total = found.len();
        let shown = total.min(group.cap(query));
        lines.push(Line::Header {
            group,
            shown,
            total,
        });
        lines.extend(found[..shown].iter().map(|(_, index)| Line::Item(*index)));
        if shown < total && group.page().is_some() {
            lines.push(Line::More { group, total });
        }
    }
    lines
}

/// The finder's index and its last results, kept between frames.
#[derive(Default)]
pub struct FinderCache {
    generation: Option<u64>,
    game: Option<String>,
    items: Vec<Found>,
    results: Option<(String, Vec<Line>)>,
}

impl FinderCache {
    /// Rebuilds the index when the project's data changed, and the results when the query or
    /// the index did.
    fn refresh(&mut self, studio: &Studio, query: &str) {
        let game = studio.game().map(str::to_string);
        if self.generation != Some(studio.project.generation) || self.game != game {
            self.items = index(studio);
            self.generation = Some(studio.project.generation);
            self.game = game;
            self.results = None;
        }
        if self
            .results
            .as_ref()
            .is_none_or(|(known, _)| known != query)
        {
            self.results = Some((query.to_string(), search(&self.items, query)));
        }
    }
}

/// The finder's keys, taken before any page sees them: a focused control under the finder
/// would otherwise press itself on Enter, and a focused field would keep Escape.
#[derive(Clone, Copy, Default)]
pub struct FinderKeys {
    up: bool,
    down: bool,
    enter: bool,
    escape: bool,
}

fn finder_keys(ctx: &egui::Context) -> FinderKeys {
    ctx.input_mut(|i| FinderKeys {
        up: i.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
        down: i.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
        enter: i.consume_key(egui::Modifiers::NONE, Key::Enter),
        escape: i.consume_key(egui::Modifiers::NONE, Key::Escape),
    })
}

fn finder(ctx: &egui::Context, studio: &mut Studio, keys: FinderKeys) {
    if !studio.finder.open {
        return;
    }
    if keys.escape {
        studio.finder.open = false;
        return;
    }
    let p = studio.palette;
    let query = studio.finder.query.clone();
    let mut cache = std::mem::take(&mut studio.finder.cache);
    cache.refresh(studio, &query);
    let lines = cache
        .results
        .as_ref()
        .map(|(_, lines)| lines.as_slice())
        .unwrap_or_default();
    let selectable: Vec<usize> = (0..lines.len())
        .filter(|&at| lines[at].selectable())
        .collect();
    let count = selectable.len();
    let selected = &mut studio.finder.selected;
    if keys.down {
        *selected = (*selected + 1).min(count.saturating_sub(1));
    }
    if keys.up {
        *selected = selected.saturating_sub(1);
    }
    *selected = (*selected).min(count.saturating_sub(1));
    let current = selectable.get(*selected).copied();
    let command_of = |line: &Line| -> Option<Command> {
        match line {
            Line::Item(index) => Some(cache.items[*index].command.clone()),
            Line::More { group, .. } => group
                .page()
                .map(|page| Command::Search(page, query.trim().to_string())),
            Line::Header { .. } => None,
        }
    };
    let mut chosen = if keys.enter {
        current.and_then(|at| command_of(&lines[at]))
    } else {
        None
    };

    let screen = ctx.content_rect();
    let width = 600.0f32.min(screen.width() - 40.0);
    let content: f32 = if lines.is_empty() {
        48.0
    } else {
        lines.iter().map(|line| line.height() + 1.0).sum()
    };
    // Sized from the lines themselves, so the list grows back after "Nothing matches".
    let height = content.min((screen.height() * 0.62).min(440.0));
    let modal = egui::Modal::new(egui::Id::new("finder"))
        .backdrop_color(Color32::from_black_alpha(if p.dark { 120 } else { 60 }))
        .frame(
            Frame::new()
                .fill(p.surface)
                .stroke(Stroke::new(1.0, p.border_strong))
                .corner_radius(14)
                .shadow(p.float_shadow())
                .inner_margin(Margin::same(8)),
        )
        .area(
            egui::Modal::default_area(egui::Id::new("finder-area"))
                .anchor(Align2::CENTER_TOP, vec2(0.0, screen.height() * 0.14)),
        )
        .show(ctx, |ui| {
            ui.set_width(width);
            let field = widgets::search_field(
                ui,
                &mut studio.finder.query,
                "Search tasks, assets, settings, modules and actions",
                width,
            );
            field.request_focus();
            if field.changed() {
                studio.finder.selected = 0;
            }
            ui.add_space(6.0);
            ui.allocate_ui(vec2(width, height), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("finder-results")
                    .max_height(height)
                    .min_scrolled_height(height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        if lines.is_empty() {
                            ui.add_space(14.0);
                            ui.vertical_centered(|ui| {
                                widgets::text(ui, "Nothing matches", size::BODY, p.text3);
                            });
                            return;
                        }
                        for (at, line) in lines.iter().enumerate() {
                            let on = current == Some(at);
                            let (rect, clicked) = finder_line(ui, &p, &cache, &query, line, on);
                            if clicked {
                                chosen = command_of(line);
                            }
                            if on && (keys.up || keys.down) {
                                ui.scroll_to_rect(rect, None);
                            }
                        }
                    });
            });
        });
    studio.finder.cache = cache;
    if let Some(command) = chosen {
        studio.finder.open = false;
        studio.run(command);
    } else if modal.should_close() {
        studio.finder.open = false;
    }
}

/// Draws one line of results: its rect, and whether it was clicked.
fn finder_line(
    ui: &mut Ui,
    p: &theme::Palette,
    cache: &FinderCache,
    query: &str,
    line: &Line,
    on: bool,
) -> (Rect, bool) {
    match line {
        Line::Header {
            group,
            shown,
            total,
        } => {
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), line.height()), Sense::hover());
            let y = rect.bottom() - 9.0;
            ui.painter().text(
                pos2(rect.left() + 12.0, y),
                Align2::LEFT_CENTER,
                group.title(),
                theme::strong(size::TINY),
                p.text3,
            );
            let counted = if shown == total {
                count(*total)
            } else {
                format!("{} of {}", count(*shown), count(*total))
            };
            ui.painter().text(
                pos2(rect.right() - 12.0, y),
                Align2::RIGHT_CENTER,
                counted,
                theme::body(size::TINY),
                p.text3,
            );
            (rect, false)
        }
        Line::Item(index) => {
            let item = &cache.items[*index];
            let (rect, response) = widgets::row(ui, line.height(), on);
            icons::paint(
                ui.painter(),
                Rect::from_center_size(
                    pos2(rect.left() + 20.0, rect.center().y),
                    Vec2::splat(16.0),
                ),
                item.icon,
                if on { p.accent } else { p.text2 },
            );
            let right = match item.state {
                Some(state) => widgets::paint_pill(
                    ui.painter(),
                    pos2(rect.right() - 10.0, rect.center().y),
                    state.label(),
                    p.state(state),
                )
                .left(),
                None => {
                    let galley = ui.painter().layout_no_wrap(
                        item.kind.clone(),
                        theme::body(size::TINY),
                        p.text3,
                    );
                    let left = rect.right() - 12.0 - galley.size().x;
                    ui.painter().galley(
                        pos2(left, rect.center().y - galley.size().y / 2.0),
                        galley,
                        p.text3,
                    );
                    left
                }
            };
            let max = right - rect.left() - 52.0;
            let at = pos2(rect.left() + 40.0, rect.center().y);
            if item.path {
                widgets::paint_path(
                    ui.painter(),
                    at,
                    &item.title,
                    theme::body(size::BODY),
                    p.text,
                    max,
                );
            } else {
                widgets::paint_truncated_centered(
                    ui.painter(),
                    at,
                    &item.title,
                    theme::body(size::BODY),
                    p.text,
                    max,
                );
            }
            (rect, response.clicked())
        }
        Line::More { group, total } => {
            let (rect, response) = widgets::row(ui, line.height(), on);
            let Some(page) = group.page() else {
                return (rect, false);
            };
            icons::paint(
                ui.painter(),
                Rect::from_center_size(
                    pos2(rect.left() + 20.0, rect.center().y),
                    Vec2::splat(14.0),
                ),
                Icon::ChevronRight,
                p.accent,
            );
            let words = if query.trim().is_empty() {
                format!("Show all {} in {}", count(*total), page.label())
            } else {
                format!(
                    "Show all {} in {} filtered by \u{201c}{}\u{201d}",
                    count(*total),
                    page.label(),
                    query.trim()
                )
            };
            widgets::paint_truncated_centered(
                ui.painter(),
                pos2(rect.left() + 40.0, rect.center().y),
                &words,
                theme::body(size::SMALL + 0.5),
                p.accent,
                rect.width() - 52.0,
            );
            (rect, response.clicked())
        }
    }
}

fn toasts(ctx: &egui::Context, studio: &Studio) {
    let p = studio.palette;
    let Some(toast) = studio.toasts.last() else {
        return;
    };
    let age = toast.at.elapsed().as_secs_f32();
    let fading_from = toast.life().as_secs_f32() - 0.4;
    let fade = (1.0 - ((age - fading_from) / 0.4).clamp(0.0, 1.0)) * (age / 0.12).clamp(0.0, 1.0);
    egui::Area::new(egui::Id::new("toast"))
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -28.0 + (1.0 - fade) * 8.0))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .show(ctx, |ui| {
            ui.set_opacity(fade);
            Frame::new()
                .fill(p.surface)
                .stroke(Stroke::new(1.0, p.border_strong))
                // A failure can run to a few lines, so it gets card corners and wraps.
                .corner_radius(if toast.failed {
                    radius::CARD
                } else {
                    radius::PILL
                })
                .shadow(p.float_shadow())
                .inner_margin(Margin::symmetric(16, 9))
                .show(ui, |ui| {
                    ui.set_max_width(480.0);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    ui.horizontal_top(|ui| {
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                        let (icon, color) = if toast.failed {
                            (Icon::Info, p.danger)
                        } else {
                            (Icon::Check, p.accent)
                        };
                        icons::paint(ui.painter(), rect, icon, color);
                        widgets::text(ui, &toast.text, size::SMALL + 0.5, p.text);
                    });
                });
        });
    ctx.request_repaint();
}

/// A button that cannot be used yet. The tooltip says what it is waiting on.
pub fn soon(ui: &mut Ui, tone: Tone, icon: Option<Icon>, label: &str, reason: &str) {
    ui.add_enabled_ui(false, |ui| {
        widgets::button(ui, tone, icon, label).on_disabled_hover_text(reason);
    });
}

/// A part of a page that is designed but not built: what it will show, what it waits on and
/// when it arrives, with its controls drawn disabled so the page already has its final shape.
pub struct Planned<'a> {
    pub icon: Icon,
    pub title: &'a str,
    /// What it will do, in a sentence or two.
    pub body: &'a str,
    /// The roadmap phase it arrives in, such as `P3`.
    pub phase: &'a str,
    /// What it waits on: a module, a crate or a file format.
    pub needs: &'a str,
    /// Controls it will have, drawn disabled.
    pub controls: &'a [&'a str],
}

impl Planned<'_> {
    /// The task "File a task" files for it.
    pub fn task(&self) -> (String, String) {
        (
            format!("Build {} in the studio", self.title.to_lowercase()),
            format!(
                "{} It needs {}. Planned for {}.",
                self.body, self.needs, self.phase
            ),
        )
    }
}

/// Draws a [`Planned`] card. True when "File a task" was clicked.
pub fn planned(ui: &mut Ui, planned: &Planned<'_>) -> bool {
    let p = theme::palette(ui.ctx());
    let mut file = false;
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (tile, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
            ui.painter().rect_filled(tile, 8, p.raised);
            icons::paint(
                ui.painter(),
                Rect::from_center_size(tile.center(), Vec2::splat(17.0)),
                planned.icon,
                p.text2,
            );
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.horizontal(|ui| {
                    widgets::strong(ui, planned.title, size::BODY);
                    widgets::pill(ui, &format!("Coming in {}", planned.phase), p.text3);
                });
                widgets::text(
                    ui,
                    &format!("Needs {}", planned.needs),
                    size::SMALL,
                    p.text3,
                );
            });
        });
        ui.add_space(8.0);
        widgets::paragraph(ui, planned.body, p.text2);
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let reason = format!(
                "Arrives in {} with {}. Nothing to do here yet.",
                planned.phase, planned.needs
            );
            for control in planned.controls {
                soon(ui, Tone::Secondary, None, control, &reason);
            }
            if widgets::button(ui, Tone::Ghost, Some(Icon::Plus), "File a task")
                .on_hover_text("File a task to build this, for an agent to pick up")
                .clicked()
            {
                file = true;
            }
        });
    });
    file
}

/// Files a feature task from a page and says so.
pub fn file_task(studio: &mut Studio, title: &str, intent: &str) {
    match studio
        .project
        .create_task(title, intent, euc_agents::TaskKind::Feature)
    {
        Ok(id) => {
            studio.toast(format!("Filed task #{id}"));
            studio.run(Command::OpenTask(id));
        }
        Err(error) => studio.toast_failure(format!("The task was not filed. {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_must_match() {
        assert!(matches("engine/content/meshes/box.gltf", "box mesh"));
        assert!(matches("#3 Fix the Box", "fix BOX"));
        assert!(!matches("Tasks", "task board"));
        assert!(matches("anything", ""));
    }

    #[test]
    fn hyphens_underscores_and_spaces_do_not_matter() {
        assert!(matches("World/cells/tier-three/0_0", "tier three"));
        assert!(matches("Build-out of the south block", "buildout"));
        assert!(matches("data/buildout/south.ron", "build out"));
        assert!(matches("wind_height_37.wav", "wind height"));
        assert!(!matches("tier-two", "tier three"));
    }

    fn item(group: Group, title: &str, task: Option<u64>) -> Found {
        let mut found = Found::new(group, Icon::Tasks, title.into(), "Task", Command::NewTask);
        found.task = task;
        found
    }

    fn titles(items: &[Found], lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|line| match line {
                Line::Header {
                    group,
                    shown,
                    total,
                } => format!("[{} {shown}/{total}]", group.title()),
                Line::Item(index) => items[*index].title.clone(),
                Line::More { total, .. } => format!("more {total}"),
            })
            .collect()
    }

    #[test]
    fn results_come_in_groups_with_counts_and_show_all() {
        let mut items = vec![
            Found::new(
                Group::Actions,
                Icon::Contrast,
                "Switch light and dark".into(),
                "Action",
                Command::ToggleTheme,
            )
            .keywords("theme dark light mode"),
            Found::new(
                Group::Actions,
                Icon::Settings,
                "Settings".into(),
                "Go to",
                Command::Go(Page::Settings),
            ),
            item(Group::Modules, "Studio settings", None),
        ];
        for id in 0..12 {
            items.push(item(
                Group::Tasks,
                &format!("#{id} Tier-three crane"),
                Some(id),
            ));
        }
        let lines = search(&items, "theme");
        assert_eq!(
            titles(&items, &lines),
            ["[ACTIONS AND PAGES 1/1]", "Switch light and dark"]
        );
        let lines = search(&items, "settings");
        assert_eq!(
            titles(&items, &lines)[..2],
            ["[ACTIONS AND PAGES 1/1]", "Settings"]
        );
        let lines = search(&items, "tier three");
        let shown = titles(&items, &lines);
        assert_eq!(shown[0], "[TASKS 8/12]");
        assert_eq!(shown.last().unwrap(), "more 12");
        assert_eq!(
            lines.len(),
            10,
            "no silent cap: the count and Show all say what is left"
        );
    }

    #[test]
    fn a_task_number_finds_that_task_first() {
        let items: Vec<Found> = [31, 310, 311, 3]
            .into_iter()
            .map(|id| item(Group::Tasks, &format!("#{id} Something"), Some(id)))
            .collect();
        let lines = search(&items, "#31");
        let shown = titles(&items, &lines);
        assert_eq!(shown[1], "#31 Something");
        assert!(!shown.contains(&"#3 Something".to_string()));
    }

    #[test]
    fn every_page_fits_a_short_window() {
        // 1024x700 leaves about 440 points between Search and the footer.
        assert_eq!(place_row(false, 600.0), 34.0);
        let row = place_row(false, 440.0);
        assert!(row < 34.0 && places_height(false, row) <= 440.0);
        assert!(places_height(true, place_row(true, 450.0)) <= 450.0);
    }

    #[test]
    fn the_detail_group_is_mounted_only_while_a_page_has_one() {
        let ctx = egui::Context::default();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let mut studio = crate::studio::Studio::new(&ctx, &root);
        let frame = |studio: &mut crate::studio::Studio| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1440.0, 900.0),
                )),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| studio.show(ui))
                .textures_delta
                .clear();
        };
        studio.page = crate::studio::Page::Home;
        frame(&mut studio);
        assert!(
            crate::resizable::shown(&ctx, "shell.detail").is_none(),
            "a page with nothing selected has no handle"
        );

        let name = studio
            .project
            .modules
            .first()
            .map(|spec| spec.name.clone())
            .expect("the repo has module specs");
        studio.page = crate::studio::Page::Engine;
        studio.engine.selected = Some(name);
        frame(&mut studio);
        frame(&mut studio);
        let open = crate::resizable::shown(&ctx, "shell.detail").expect("detail group");
        assert_eq!(open.pass + 1, ctx.cumulative_pass_nr());
        assert!(
            (open.panels[1].width() - DETAIL_DEFAULT).abs() < 1.0,
            "the detail opens at {DETAIL_DEFAULT}, got {}",
            open.panels[1].width()
        );
        assert!((open.hits[0].width() - 10.0).abs() < 1.0);
        let page_width = open.panels[0].width();

        studio.engine.selected = None;
        frame(&mut studio);
        let closed = crate::resizable::shown(&ctx, "shell.detail").unwrap();
        assert!(
            closed.pass + 1 < ctx.cumulative_pass_nr(),
            "closing the detail removes the group, so the page takes the width back"
        );
        assert!(page_width > 0.0);
    }

    #[test]
    fn counts_read_with_commas() {
        assert_eq!(count(7), "7");
        assert_eq!(count(1234), "1,234");
        assert_eq!(count(18_338_000), "18,338,000");
    }
}
