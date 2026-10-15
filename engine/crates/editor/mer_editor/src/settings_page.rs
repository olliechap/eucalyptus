//! Settings cards, composed from the Mira library.
//! Game is the project. Eucalyptus is the app. The column is 720px.

use egui::{pos2, vec2, Align2, Color32, Stroke};

use crate::components::{
    card_sections, field_label, field_row, kbd, muted_value, scroll_y, slider_sized, switch,
    text_input, text_input_width,
};
use crate::frame::{self, DOC};
use crate::map_view::{detail, map_view};
use crate::shell::SettingsSection;
use crate::studio::Studio;
use crate::theme::{MUTED, RING_V1, STUB, TEXT};

pub(crate) fn show(ui: &mut egui::Ui, studio: &mut Studio) {
    let visible = visible(studio);
    if !visible.contains(&studio.settings_section) {
        if let Some(section) = visible.first().copied() {
            studio.settings_section = section;
        }
    }
    let Some(section) = visible
        .iter()
        .copied()
        .find(|section| *section == studio.settings_section)
        .or_else(|| visible.first().copied())
    else {
        let rect = ui.max_rect();
        crate::components::empty_paint(ui, rect, None, "No settings match.", "");
        return;
    };
    if section == SettingsSection::Engine {
        engine(ui, studio);
        return;
    }
    let full = ui.max_rect();
    scroll_y(ui, "settings-cards", |ui| {
        let column = frame::column(
            egui::Rect::from_min_max(
                pos2(full.left(), full.top() + 32.0),
                pos2(full.right(), full.bottom()),
            ),
            false,
            40.0,
        );
        ui.add_space(32.0);
        ui.horizontal(|ui| {
            ui.add_space(40.0);
            ui.vertical(|ui| {
                ui.set_width(column.width().min(DOC));
                frame::semibold(
                    ui,
                    pos2(ui.cursor().min.x, ui.cursor().min.y + 16.0),
                    Align2::LEFT_CENTER,
                    section.label(),
                    24.0,
                    TEXT,
                );
                ui.add_space(40.0);
                body(ui, studio, section);
                ui.add_space(32.0);
            });
        });
    });
}

fn engine(ui: &mut egui::Ui, studio: &mut Studio) {
    let full = ui.max_rect();
    scroll_y(ui, "settings-engine", |ui| {
        ui.add_space(32.0);
        ui.horizontal(|ui| {
            ui.add_space(40.0);
            ui.vertical(|ui| {
                ui.set_width(DOC.min(full.width() - 80.0).max(80.0));
                frame::semibold(
                    ui,
                    pos2(ui.cursor().min.x, ui.cursor().min.y + 16.0),
                    Align2::LEFT_CENTER,
                    "Engine",
                    24.0,
                    TEXT,
                );
                ui.add_space(40.0);
                card_sections(ui, "Pin", |ui| {
                    field_row(ui, "Engine pin", "No engine version is installed.", |ui| {
                        muted_value(ui, &studio.settings.pin);
                    });
                }, None);
                ui.add_space(16.0);
                ui.label(
                    egui::RichText::new("Seven layers. A line is a dependency. Hover brightens those lines. The ring is what this tree has built.")
                        .size(13.0)
                        .color(MUTED),
                );
                ui.add_space(12.0);
                legend(ui);
            });
        });
        ui.add_space(12.0);
        map_view(ui, studio);
        detail(ui, studio);
        ui.add_space(24.0);
    });
}

fn legend(ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        ring(ui, Color32::from_rgb(72, 76, 82), 0.0);
        ui.label(egui::RichText::new("Not started").size(12.0).color(MUTED));
        ring(ui, STUB, 0.55);
        ui.label(egui::RichText::new("Stub").size(12.0).color(MUTED));
        ring(ui, RING_V1, 1.0);
        ui.label(egui::RichText::new("v1").size(12.0).color(MUTED));
    });
}

fn ring(ui: &mut egui::Ui, color: Color32, amount: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(16.0, 16.0), egui::Sense::hover());
    ui.painter().circle_stroke(
        rect.center(),
        6.0,
        Stroke::new(1.5, Color32::from_rgb(72, 76, 82)),
    );
    if amount > 0.0 {
        let sweep = std::f32::consts::TAU * amount;
        let points = 24;
        let mut previous = None;
        for step in 0..=points {
            let t = sweep * step as f32 / points as f32 - std::f32::consts::FRAC_PI_2;
            let point = pos2(
                rect.center().x + t.cos() * 6.0,
                rect.center().y + t.sin() * 6.0,
            );
            if let Some(previous) = previous {
                ui.painter()
                    .line_segment([previous, point], Stroke::new(1.5, color));
            }
            previous = Some(point);
        }
    }
}

fn body(ui: &mut egui::Ui, studio: &mut Studio, section: SettingsSection) {
    match section {
        SettingsSection::General => general(ui, studio),
        SettingsSection::Display => display(ui, studio),
        SettingsSection::Audio => audio(ui, studio),
        SettingsSection::Controls => controls(ui),
        SettingsSection::Gameplay => {
            note(ui, "Gameplay", "This project has not registered tunables.")
        }
        SettingsSection::World => note(ui, "World", "No gravity or units are set."),
        SettingsSection::Physics => note(ui, "Physics", "Not set up."),
        SettingsSection::Graphics => note(ui, "Graphics", "Not set up."),
        SettingsSection::Network => note(ui, "Network", "Not set up."),
        SettingsSection::Accessibility => note(ui, "Accessibility", "Not set up."),
        SettingsSection::Publishing => note(ui, "Publishing", "Not set up."),
        SettingsSection::Editor => note(ui, "Editor", "No theme or keymap yet."),
        SettingsSection::Account => note(ui, "Account", "Local. No sign-in."),
        SettingsSection::Agents => note(ui, "Agents", "This page does not store a key."),
        SettingsSection::Engine => {}
    }
}

fn general(ui: &mut egui::Ui, studio: &mut Studio) {
    let mut name = studio.project_name().to_string();
    card_sections(
        ui,
        "Project",
        |ui| {
            field_row(ui, "Name", "", |ui| {
                ui.set_min_width(200.0);
                text_input(ui, &mut name, "Project name");
            });
            field_row(ui, "Icon", "", |ui| muted_value(ui, "No icon is set."));
            field_row(ui, "Engine pin", "No engine version is installed.", |ui| {
                muted_value(ui, "Not pinned");
            });
        },
        None,
    );
    if let Some(index) = studio.launcher.selected {
        if let Some(project) = studio.launcher.projects.get_mut(index) {
            if project.name != name && !name.trim().is_empty() {
                project.name = name;
            }
        }
    }
}

fn display(ui: &mut egui::Ui, studio: &mut Studio) {
    let mut width = studio.settings.width.to_string();
    let mut height = studio.settings.height.to_string();
    card_sections(
        ui,
        "Display",
        |ui| {
            field_row(ui, "Size", "", |ui| {
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    field_label(ui, "Width");
                    text_input_width(ui, &mut width, "1280", 64.0);
                    ui.add_space(10.0);
                    field_label(ui, "Height");
                    text_input_width(ui, &mut height, "800", 64.0);
                });
            });
            field_row(
                ui,
                "Fullscreen",
                "Stores the choice. The window does not resize yet.",
                |ui| {
                    if switch(ui, studio.settings.fullscreen).clicked() {
                        studio.settings.fullscreen = !studio.settings.fullscreen;
                    }
                },
            );
        },
        None,
    );
    if let Ok(value) = width.parse::<u32>() {
        if (320..7680).contains(&value) {
            studio.settings.width = value;
        }
    }
    if let Ok(value) = height.parse::<u32>() {
        if (240..4320).contains(&value) {
            studio.settings.height = value;
        }
    }
}

fn audio(ui: &mut egui::Ui, studio: &mut Studio) {
    card_sections(
        ui,
        "Audio",
        |ui| {
            field_row(ui, "Volume", "This does not change audio.", |ui| {
                let next = slider_sized(ui, studio.settings.volume as f32 / 100.0, 160.0, true);
                studio.settings.volume = (next * 100.0).round().clamp(0.0, 100.0) as u32;
            });
        },
        None,
    );
}

fn controls(ui: &mut egui::Ui) {
    card_sections(
        ui,
        "Controls",
        |ui| {
            field_row(ui, "Confirm", "A label. It does not remap yet.", |ui| {
                kbd(ui, "Enter");
            });
            field_row(ui, "Back", "A label. It does not remap yet.", |ui| {
                kbd(ui, "Escape");
            });
        },
        None,
    );
}

fn note(ui: &mut egui::Ui, header: &str, text: &str) {
    card_sections(
        ui,
        header,
        |ui| {
            field_row(ui, header, text, |_| {});
        },
        None,
    );
}

pub(crate) fn visible(studio: &Studio) -> Vec<SettingsSection> {
    SettingsSection::GAME
        .into_iter()
        .chain(SettingsSection::APP)
        .filter(|section| section.matches(&studio.settings_query))
        .collect()
}
