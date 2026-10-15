//! Settings cards, composed from the Mira library.
//! Game is the project. Eucalyptus is the app.

use crate::components::{card, empty, item, kbd, label, slider, switch, text_input};
use crate::map_view::{detail, map_view};
use crate::shell::SettingsSection;
use crate::studio::Studio;
use crate::theme::{MUTED, TEXT, TEXT_SM};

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
        ui.add_space(28.0);
        empty(ui, "No settings match.", "");
        return;
    };
    if section == SettingsSection::Engine {
        page_title(ui, section.label());
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new("No engine version is installed.")
                .size(12.0)
                .color(MUTED),
        );
        ui.add_space(12.0);
        map_view(ui, studio);
        detail(ui, studio);
        return;
    }
    crate::components::scroll_y(ui, "settings-cards", |ui| {
        ui.add_space(28.0);
        let width = (ui.available_width() - 56.0).clamp(80.0, 720.0);
        ui.horizontal(|ui| {
            ui.add_space(28.0);
            ui.vertical(|ui| {
                ui.set_width(width);
                page_title(ui, section.label());
                ui.add_space(18.0);
                body(ui, studio, section);
            });
        });
        ui.add_space(28.0);
    });
}

fn page_title(ui: &mut egui::Ui, title: &str) {
    ui.label(egui::RichText::new(title).size(22.0).color(TEXT));
    let _ = TEXT_SM;
}

fn body(ui: &mut egui::Ui, studio: &mut Studio, section: SettingsSection) {
    match section {
        SettingsSection::General => general(ui, studio),
        SettingsSection::Display => display(ui, studio),
        SettingsSection::Audio => audio(ui, studio),
        SettingsSection::Controls => controls(ui, studio),
        SettingsSection::Gameplay => sentence(ui, "No tunables are registered."),
        SettingsSection::World => sentence(ui, "Gravity, time, and units are not set."),
        SettingsSection::Physics => sentence(ui, "Physics is not set up."),
        SettingsSection::Graphics => sentence(ui, "Graphics settings are not set up."),
        SettingsSection::Network => sentence(ui, "Network settings are not set up."),
        SettingsSection::Accessibility => sentence(ui, "Accessibility options are not set up."),
        SettingsSection::Publishing => sentence(ui, "Publishing is not set up."),
        SettingsSection::Editor => sentence(ui, "Theme, type size, and keymap are not set up."),
        SettingsSection::Account => sentence(ui, "This studio is local. There is no sign-in."),
        SettingsSection::Agents => {
            sentence(ui, "Keys stay with you. This page does not store one.")
        }
        SettingsSection::Engine => {}
    }
}

fn general(ui: &mut egui::Ui, studio: &mut Studio) {
    let mut name = studio.project_name().to_string();
    card(ui, |ui| {
        label(ui, "Name");
        ui.add_space(6.0);
        text_input(ui, &mut name, "Project name");
        ui.add_space(12.0);
        item(ui, "Icon", "No icon is set.", |_| {});
        ui.add_space(8.0);
        item(ui, "Engine pin", &studio.settings.pin.clone(), |_| {});
    });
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
    card(ui, |ui| {
        label(ui, "Size");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width(96.0);
                text_input(ui, &mut width, "Width");
            });
            ui.vertical(|ui| {
                ui.set_width(96.0);
                text_input(ui, &mut height, "Height");
            });
        });
        ui.add_space(12.0);
        item(
            ui,
            "Fullscreen",
            "Stores the choice. The window does not resize yet.",
            |ui| {
                if switch(ui, studio.settings.fullscreen).clicked() {
                    studio.settings.fullscreen = !studio.settings.fullscreen;
                }
            },
        );
    });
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
    card(ui, |ui| {
        label(ui, "Volume");
        ui.add_space(8.0);
        let next = slider(ui, studio.settings.volume as f32 / 100.0);
        studio.settings.volume = (next * 100.0).round().clamp(0.0, 100.0) as u32;
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new("This does not change audio.")
                .size(12.0)
                .color(MUTED),
        );
    });
}

fn controls(ui: &mut egui::Ui, studio: &mut Studio) {
    let mut confirm = studio.settings.confirm.clone();
    let mut back = studio.settings.back.clone();
    card(ui, |ui| {
        item(ui, "Confirm", "A label, not a remapped key.", |ui| {
            kbd(ui, &confirm);
        });
        ui.add_space(8.0);
        text_input(ui, &mut confirm, "Confirm");
        ui.add_space(12.0);
        item(ui, "Back", "A label, not a remapped key.", |ui| {
            kbd(ui, &back);
        });
        ui.add_space(8.0);
        text_input(ui, &mut back, "Back");
    });
    if !confirm.trim().is_empty() {
        studio.settings.confirm = confirm;
    }
    if !back.trim().is_empty() {
        studio.settings.back = back;
    }
}

fn sentence(ui: &mut egui::Ui, text: &str) {
    empty(ui, text, "");
}

pub(crate) fn visible(studio: &Studio) -> Vec<SettingsSection> {
    SettingsSection::GAME
        .into_iter()
        .chain(SettingsSection::APP)
        .filter(|section| section.matches(&studio.settings_query))
        .collect()
}
