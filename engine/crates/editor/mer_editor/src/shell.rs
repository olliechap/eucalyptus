//! The window's frame: sidebar, detail panel, page area, the finder (Ctrl K) and toasts.

use egui::{
    pos2, vec2, Align, Align2, Color32, CursorIcon, Frame, Key, Layout, Margin, Panel, Rect, Sense,
    Stroke, StrokeKind, Ui, Vec2,
};

use crate::icons::{self, Icon};
use crate::pages;
use crate::studio::{Command, Page, Studio};
use crate::theme::{self, radius, size};
use crate::widgets::{self, Tone};

const RAIL: f32 = 60.0;
const SIDEBAR: f32 = 252.0;

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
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

    if pages::has_detail(studio) {
        Panel::right("detail")
            .resizable(true)
            .default_size(380.0)
            .size_range(320.0..=600.0)
            .frame(
                Frame::new()
                    .fill(p.surface)
                    .inner_margin(Margin::symmetric(20, 16)),
            )
            .show(ui, |ui| {
                // Long text wraps here; it never widens the panel past its edge. The panel
                // keeps the size of its content, so fill it, or a narrow page shrinks it for
                // every page after.
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                ui.set_min_width(ui.available_width());
                pages::detail(ui, studio)
            });
    }

    egui::CentralPanel::default()
        .frame(Frame::new().fill(p.canvas))
        .show(ui, |ui| pages::show(ui, studio));

    finder(ui.ctx(), studio);
    toasts(ui.ctx(), studio);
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
                let game = studio
                    .project
                    .games
                    .first()
                    .map_or("Eucalyptus".to_string(), |game| {
                        format!("Eucalyptus · {game}")
                    });
                widgets::text(ui, &game, size::TINY, p.text3);
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::icon_button(ui, Icon::Sidebar, "Hide sidebar (Ctrl B)").clicked() {
                    studio.run(Command::ToggleSidebar);
                }
            });
        }
    });
    if collapsed && widgets::icon_button(ui, Icon::Sidebar, "Show sidebar (Ctrl B)").clicked() {
        studio.run(Command::ToggleSidebar);
    }
    ui.add_space(12.0);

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
    ui.add_space(14.0);

    // Places.
    let [todo, running, review] = studio.project.open_counts();
    for page in Page::MAIN {
        let badge = match page {
            Page::Tasks if review > 0 => Some((review.to_string(), p.review)),
            Page::Tasks if todo + running > 0 => Some(((todo + running).to_string(), p.text3)),
            Page::Changes if !studio.project.changes.files.is_empty() => {
                Some((studio.project.changes.files.len().to_string(), p.text3))
            }
            _ => None,
        };
        if widgets::nav_item(
            ui,
            page_icon(page),
            page.label(),
            studio.page == page,
            badge,
            collapsed,
        )
        .clicked()
        {
            studio.run(Command::Go(page));
        }
    }

    // Open tasks, newest first.
    let mut open: Vec<_> = studio
        .project
        .tasks
        .iter()
        .filter(|task| task.state.is_open())
        .map(|task| (task.updated_ms, task.id, task.state, task.title.clone()))
        .collect();
    open.sort_by_key(|task| std::cmp::Reverse(task.0));
    if !collapsed && !open.is_empty() {
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            ui.add_space(10.0);
            widgets::section(ui, "OPEN TASKS");
        });
        ui.add_space(4.0);
        for (_, id, state, title) in open.into_iter().take(8) {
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
            if response.on_hover_text(state.label()).clicked() {
                studio.run(Command::OpenTask(id));
            }
        }
    }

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
        .clicked()
        {
            studio.run(Command::Go(Page::Settings));
        }
        ui.add_space(4.0);
        presence(ui, studio, collapsed);
    });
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

/// The agent that called a tool most recently, so a person can see work happening.
fn presence(ui: &mut Ui, studio: &mut Studio, collapsed: bool) {
    let p = studio.palette;
    let last = studio.project.agents_seen().first().map(|entry| {
        let fresh = widgets::ago(entry.at_ms);
        let active = !fresh.ends_with(" h ago") && !fresh.ends_with(" d ago");
        (entry.client.clone(), fresh, active)
    });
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
    mer_agents::Harness::find(client)
        .map(|harness| harness.name.to_string())
        .unwrap_or_else(|| client.to_string())
}

pub fn page_icon(page: Page) -> Icon {
    match page {
        Page::Home => Icon::Home,
        Page::Tasks => Icon::Tasks,
        Page::World => Icon::World,
        Page::Content => Icon::Content,
        Page::Changes => Icon::Changes,
        Page::Agents => Icon::Agents,
        Page::Engine => Icon::Engine,
        Page::Settings => Icon::Settings,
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

/// One result in the finder.
struct Found {
    icon: Icon,
    title: String,
    kind: &'static str,
    command: Command,
}

fn found(studio: &Studio) -> Vec<Found> {
    let mut all = vec![Found {
        icon: Icon::Plus,
        title: "New task".into(),
        kind: "Action",
        command: Command::NewTask,
    }];
    for page in Page::MAIN.into_iter().chain([Page::Settings]) {
        all.push(Found {
            icon: page_icon(page),
            title: page.label().into(),
            kind: "Go to",
            command: Command::Go(page),
        });
    }
    all.extend([
        Found {
            icon: Icon::Sidebar,
            title: "Show or hide the sidebar".into(),
            kind: "Action",
            command: Command::ToggleSidebar,
        },
        Found {
            icon: Icon::Contrast,
            title: "Switch light and dark".into(),
            kind: "Action",
            command: Command::ToggleTheme,
        },
        Found {
            icon: Icon::Refresh,
            title: "Refresh everything".into(),
            kind: "Action",
            command: Command::Refresh,
        },
    ]);
    let project = &studio.project;
    all.extend(project.tasks.iter().rev().map(|task| Found {
        icon: Icon::Tasks,
        title: format!("#{} {}", task.id, task.title),
        kind: "Task",
        command: Command::OpenTask(task.id),
    }));
    all.extend(project.assets.iter().map(|asset| Found {
        icon: pages::content::kind_icon(asset.kind),
        title: asset.path.clone(),
        kind: "Asset",
        command: Command::OpenAsset(asset.path.clone()),
    }));
    all.extend(project.modules.iter().map(|spec| Found {
        icon: Icon::Engine,
        title: format!("{} ({})", spec.title, spec.group),
        kind: "Module",
        command: Command::OpenModule(spec.name.clone()),
    }));
    all.extend(project.settings.settings().map(|(module, setting)| Found {
        icon: Icon::Settings,
        title: format!("{} ({})", setting.name, module.module),
        kind: "Setting",
        command: Command::OpenSetting(setting.key.clone()),
    }));
    all.extend(project.changes.files.iter().map(|file| Found {
        icon: Icon::Changes,
        title: file.path.clone(),
        kind: "Change",
        command: Command::OpenChange(file.path.clone()),
    }));
    all
}

/// Every word of `query` appears in `text`, ignoring case.
pub fn matches(text: &str, query: &str) -> bool {
    let text = text.to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| text.contains(word))
}

fn finder(ctx: &egui::Context, studio: &mut Studio) {
    if !studio.finder.open {
        return;
    }
    let p = studio.palette;
    let query = studio.finder.query.clone();
    let mut results: Vec<Found> = found(studio)
        .into_iter()
        .filter(|item| matches(&format!("{} {}", item.title, item.kind), &query))
        .collect();
    if !query.is_empty() {
        let lower = query.to_lowercase();
        results.sort_by_key(|item| !item.title.to_lowercase().starts_with(&lower));
    }
    results.truncate(60);
    let count = results.len();
    // Taken before the search field sees them: a focused field would keep Escape for itself.
    let (up, down, enter, escape) = ctx.input_mut(|i| {
        (
            i.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
            i.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
            i.consume_key(egui::Modifiers::NONE, Key::Enter),
            i.consume_key(egui::Modifiers::NONE, Key::Escape),
        )
    });
    if escape {
        studio.finder.open = false;
        return;
    }
    let selected = &mut studio.finder.selected;
    if down {
        *selected = (*selected + 1).min(count.saturating_sub(1));
    }
    if up {
        *selected = selected.saturating_sub(1);
    }
    *selected = (*selected).min(count.saturating_sub(1));
    let mut chosen = enter
        .then(|| results.get(*selected).map(|item| item.command.clone()))
        .flatten();

    let screen = ctx.content_rect();
    let width = 600.0f32.min(screen.width() - 40.0);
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
                "Search tasks, assets, modules and actions",
                width,
            );
            field.request_focus();
            if field.changed() {
                studio.finder.selected = 0;
            }
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .max_height(380.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    if results.is_empty() {
                        ui.add_space(12.0);
                        ui.vertical_centered(|ui| {
                            widgets::text(ui, "Nothing matches", size::BODY, p.text3);
                        });
                        ui.add_space(12.0);
                    }
                    for (index, item) in results.iter().enumerate() {
                        let on = index == studio.finder.selected;
                        let (rect, response) = widgets::row(ui, 36.0, on);
                        if on && (up || down) {
                            ui.scroll_to_rect(rect, None);
                        }
                        icons::paint(
                            ui.painter(),
                            Rect::from_center_size(
                                pos2(rect.left() + 20.0, rect.center().y),
                                Vec2::splat(16.0),
                            ),
                            item.icon,
                            if on { p.accent } else { p.text2 },
                        );
                        widgets::paint_truncated_centered(
                            ui.painter(),
                            pos2(rect.left() + 40.0, rect.center().y),
                            &item.title,
                            theme::body(size::BODY),
                            p.text,
                            rect.width() - 120.0,
                        );
                        ui.painter().text(
                            pos2(rect.right() - 12.0, rect.center().y),
                            Align2::RIGHT_CENTER,
                            item.kind,
                            theme::body(size::TINY),
                            p.text3,
                        );
                        if response.clicked() {
                            chosen = Some(item.command.clone());
                        }
                    }
                });
        });
    if let Some(command) = chosen {
        studio.finder.open = false;
        studio.run(command);
    } else if modal.should_close() {
        studio.finder.open = false;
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
}
