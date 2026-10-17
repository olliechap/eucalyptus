//! One module per sidebar place. Each has a `State`, a `show` for the page and, when something
//! is selected, a `detail` for the panel on the right.

pub mod agents;
pub mod builds;
pub mod changes;
pub mod content;
pub mod engine;
pub mod goldens;
pub mod graphs;
pub mod home;
pub mod live;
pub mod new_game;
pub mod reports;
pub mod review;
pub mod settings;
pub mod story;
pub mod tasks;
pub mod world;

use egui::Ui;

use crate::studio::{Page, Studio};

/// Why Run is greyed out.
pub const NO_RUNNER: &str = "Run opens a terminal with an agent working on the task. Install Claude Code, or set up another harness on the Agents page.";

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    if studio.page != Page::Graphs {
        graphs::release_focus(studio);
    }
    match studio.page {
        Page::Home => home::show(ui, studio),
        Page::Tasks => tasks::show(ui, studio),
        Page::Review => review::show(ui, studio),
        Page::World => world::show(ui, studio),
        Page::Story => story::show(ui, studio),
        Page::Reports => reports::show(ui, studio),
        Page::Goldens => goldens::show(ui, studio),
        Page::Builds => builds::show(ui, studio),
        Page::Live => live::show(ui, studio),
        Page::Content => content::show(ui, studio),
        Page::Graphs => graphs::show(ui, studio),
        Page::Changes => changes::show(ui, studio),
        Page::Agents => agents::show(ui, studio),
        Page::Engine => engine::show(ui, studio),
        Page::Settings => settings::show(ui, studio),
        Page::NewGame => new_game::show(ui, studio),
    }
}

pub fn has_detail(studio: &Studio) -> bool {
    match studio.page {
        Page::Tasks => studio
            .tasks
            .selected
            .is_some_and(|id| studio.project.task(id).is_some()),
        Page::Review => studio
            .review
            .selected
            .is_some_and(|id| studio.project.task(id).is_some()),
        // World docks its inspector beside the viewport instead.
        Page::Content => studio.content.selected.is_some(),
        Page::Graphs => graphs::has_detail(studio),
        Page::Agents => studio.agents.tool.is_some(),
        Page::Engine => studio.engine.selected.is_some(),
        Page::Settings => studio.settings_page.selected.is_some(),
        _ => false,
    }
}

pub fn detail(ui: &mut Ui, studio: &mut Studio) {
    match studio.page {
        Page::Tasks | Page::Review => tasks::detail(ui, studio),
        Page::Content => content::detail(ui, studio),
        Page::Graphs => graphs::detail(ui, studio),
        Page::Agents => agents::detail(ui, studio),
        Page::Engine => engine::detail(ui, studio),
        Page::Settings => settings::detail(ui, studio),
        _ => {}
    }
}

/// Esc: let go of whatever the detail panel shows.
pub fn close_detail(studio: &mut Studio) {
    match studio.page {
        Page::Tasks | Page::Review => tasks::close_detail(studio),
        Page::Content => studio.content.selected = None,
        Page::Graphs => graphs::close_detail(studio),
        Page::Agents => studio.agents.tool = None,
        Page::Engine => studio.engine.selected = None,
        Page::Settings => studio.settings_page.selected = None,
        _ => {}
    }
}

/// The detail panel's title row, with a close button.
pub fn detail_header(ui: &mut Ui, title: &str, subtitle: &str) -> bool {
    let p = crate::theme::palette(ui.ctx());
    let mut close = false;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_max_width(ui.available_width() - 40.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add(
                egui::Label::new(
                    egui::RichText::new(title)
                        .font(crate::theme::strong(crate::theme::size::HEADING + 2.0))
                        .color(p.text),
                )
                .wrap(),
            );
            if !subtitle.is_empty() {
                crate::widgets::text(ui, subtitle, crate::theme::size::SMALL, p.text3);
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
            close =
                crate::widgets::icon_button(ui, crate::icons::Icon::Close, "Close (Esc)").clicked();
        });
    });
    ui.add_space(10.0);
    close
}
