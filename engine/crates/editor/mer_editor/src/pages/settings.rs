//! Settings: appearance, this project's folders, shortcuts, and what is still to come.

use egui::{Align, Frame, Layout, Margin, Ui};

use crate::icons::Icon;
use crate::shell;
use crate::studio::{Command, Settings, Studio, ThemeChoice};
use crate::theme::size;
use crate::widgets::{self, Tone};

const SHORTCUTS: [(&str, &str); 8] = [
    ("Ctrl K", "Search tasks, assets, modules and actions"),
    ("Ctrl N", "New task"),
    ("Ctrl B", "Show or hide the sidebar"),
    (
        "Ctrl 1 to 7",
        "Go to Home, Tasks, World, Content, Changes, Agents, Engine",
    ),
    ("Ctrl ,", "Settings"),
    (
        "Enter",
        "Add the task in the composer (Shift Enter for a new line)",
    ),
    ("Esc", "Close the detail panel or the search"),
    ("F5", "Look for changes on disk now"),
];

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    shell::header(
        ui,
        "Settings",
        &format!("Saved for this project in {}.", Settings::FILE),
        |_| {},
    );
    egui::ScrollArea::vertical()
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
                    ui.set_max_width(760.0);
                    appearance(ui, studio);
                    ui.add_space(14.0);
                    project(ui, studio);
                    ui.add_space(14.0);
                    keyboard(ui, studio);
                    ui.add_space(14.0);
                    later(ui);
                    ui.add_space(14.0);
                    about(ui, studio);
                });
        });
}

/// A title and hint on the left and a control on the right, centred on one row.
fn setting(ui: &mut Ui, title: &str, hint: &str, control: impl FnOnce(&mut Ui)) {
    let p = crate::theme::palette(ui.ctx());
    let line = |ui: &Ui, font: egui::FontId| {
        ui.painter()
            .layout_no_wrap("Ag".into(), font, p.text)
            .size()
            .y
    };
    let mut block = line(ui, crate::theme::strong(size::BODY));
    if !hint.is_empty() {
        block += 1.0 + line(ui, crate::theme::body(size::SMALL));
    }
    ui.horizontal(|ui| {
        ui.set_min_height(44.0);
        // A block of known height, so the row's centre alignment applies to it.
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width() * 0.62, block),
            Layout::top_down(Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                widgets::strong(ui, title, size::BODY);
                if !hint.is_empty() {
                    widgets::text(ui, hint, size::SMALL, p.text3);
                }
            },
        );
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
}

fn appearance(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        widgets::strong(ui, "Appearance", size::HEADING);
        ui.add_space(6.0);
        let mut theme = studio.settings.theme;
        setting(ui, "Theme", "", |ui| {
            widgets::segmented(
                ui,
                &mut theme,
                &[(ThemeChoice::Dark, "Dark"), (ThemeChoice::Light, "Light")],
            );
        });
        let mut scale = (studio.settings.scale * 100.0).round() as u32;
        setting(ui, "Interface size", "Text and controls together", |ui| {
            widgets::segmented(
                ui,
                &mut scale,
                &[
                    (90, "90%"),
                    (100, "100%"),
                    (110, "110%"),
                    (125, "125%"),
                    (150, "150%"),
                ],
            );
        });
        let ctx = ui.ctx().clone();
        studio.change_settings(&ctx, |settings| {
            settings.theme = theme;
            settings.scale = scale as f32 / 100.0;
        });
        widgets::divider(ui);
        ui.add_space(6.0);
        let ui_font = studio
            .fonts
            .ui
            .clone()
            .unwrap_or_else(|| "egui's built-in font".into());
        let mono = studio
            .fonts
            .mono
            .clone()
            .unwrap_or_else(|| "egui's built-in font".into());
        widgets::text(
            ui,
            &format!("Text uses {ui_font} and code uses {mono}, found on this computer."),
            size::SMALL,
            p.text3,
        );
    });
}

fn project(ui: &mut Ui, studio: &mut Studio) {
    let root = studio.root().display().to_string();
    let games = if studio.project.games.is_empty() {
        "None yet".to_string()
    } else {
        studio.project.games.join(", ")
    };
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        widgets::strong(ui, "Project", size::HEADING);
        ui.add_space(6.0);
        setting(ui, "Folder", &root, |ui| {
            if widgets::icon_button(ui, Icon::Copy, "Copy").clicked() {
                studio.run(Command::Copy(root.clone(), "the folder"));
            }
        });
        setting(ui, "Games", &games, |_| {});
        setting(
            ui,
            "Task board",
            ".eucalyptus/tasks/, one JSON file per task",
            |_| {},
        );
        setting(
            ui,
            "Agent activity",
            ".eucalyptus/audit.jsonl, every tool call",
            |_| {},
        );
        setting(
            ui,
            "Switch project",
            "Open another Eucalyptus project",
            |ui| {
                shell::soon(
                ui,
                Tone::Secondary,
                Some(Icon::Folder),
                "Open",
                "Opening other projects from the studio is not built yet. Start the studio with --root <folder>.",
            );
            },
        );
    });
}

fn keyboard(ui: &mut Ui, studio: &Studio) {
    let p = studio.palette;
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        widgets::strong(ui, "Keyboard", size::HEADING);
        widgets::text(ui, "Ctrl is Cmd on a Mac.", size::SMALL, p.text3);
        ui.add_space(8.0);
        for (keys, what) in SHORTCUTS {
            ui.horizontal(|ui| {
                ui.set_min_height(28.0);
                widgets::text(ui, what, size::BODY - 0.5, p.text2);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    widgets::kbd(ui, keys);
                });
            });
        }
    });
}

fn later(ui: &mut Ui) {
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        widgets::strong(ui, "Coming later", size::HEADING);
        ui.add_space(6.0);
        for (title, hint, icon, label, reason) in [
            (
                "Work together",
                "See who else is in the project, with locks and live edits",
                Icon::People,
                "Invite",
                "Needs the collaboration module, which is not built yet.",
            ),
            (
                "Ship a build",
                "Package the game for players",
                Icon::Build,
                "Package",
                "Needs the build system's packaging step, which is not built yet.",
            ),
            (
                "High contrast",
                "A theme with stronger edges and text",
                Icon::Contrast,
                "Turn on",
                "Not built yet.",
            ),
        ] {
            setting(ui, title, hint, |ui| {
                shell::soon(ui, Tone::Secondary, Some(icon), label, reason);
            });
        }
    });
}

fn about(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    widgets::card(ui, |ui| {
        ui.set_width(ui.available_width());
        widgets::strong(ui, "About", size::HEADING);
        widgets::text(
            ui,
            &format!("Eucalyptus studio {}", env!("CARGO_PKG_VERSION")),
            size::SMALL,
            p.text3,
        );
        ui.add_space(6.0);
        for (title, path) in [
            ("Studio guide", "docs/studio.md"),
            ("Agents guide", "docs/agents.md"),
            ("Engine design", "docs/game-engine/README.md"),
        ] {
            setting(ui, title, path, |ui| {
                if widgets::icon_button(ui, Icon::Copy, "Copy path").clicked() {
                    studio.run(Command::Copy(path.to_string(), "the path"));
                }
            });
        }
    });
}
