//! The cvar browser: every setting the engine reads today, with its value now, and the cvars
//! of a running session.
//!
//! Click a row to inspect it; `Ctrl` click adds it to the selection, to edit several settings
//! of one kind together. Toggles switch in place. Every change is a command, so it is in the
//! edit history and `Ctrl Z` takes it back.

use egui::{pos2, Align2, Ui};
use mer_editor_core::SelectionItem;
use mer_reflect::settings::{Kind, Scope, SettingValue};
use serde_json::json;

use crate::studio::{Command, Studio};
use crate::theme::{self, size};
use crate::widgets;

#[derive(Default)]
pub struct State {
    pub search: String,
}

struct Line {
    key: String,
    name: String,
    scope: Scope,
    value: SettingValue,
    saved: bool,
    shown: String,
    toggle: bool,
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    widgets::search_field(
        ui,
        &mut studio.panels.cvars.search,
        "Find a setting or cvar",
        ui.available_width().min(280.0),
    );
    ui.add_space(8.0);
    let query = studio.panels.cvars.search.trim().to_lowercase();
    let game = studio.game().map(str::to_string);
    let saved = studio.project.saved_values(game.as_deref());
    let prefs = crate::editing::studio_values(&studio.settings);
    let lines: Vec<Line> = studio
        .project
        .settings
        .settings()
        .filter(|(_, setting)| setting.live && setting.scope != Scope::Session)
        .filter(|(_, setting)| {
            query.is_empty()
                || setting.key.to_lowercase().contains(&query)
                || setting.name.to_lowercase().contains(&query)
        })
        .map(|(_, setting)| {
            let (value, is_saved) = match setting.scope {
                Scope::Studio => (
                    prefs
                        .get(&setting.key)
                        .cloned()
                        .unwrap_or_else(|| setting.default.clone()),
                    true,
                ),
                _ => match saved.get(&setting.key) {
                    Some(value) => (value.clone(), true),
                    None => (setting.default.clone(), false),
                },
            };
            Line {
                key: setting.key.clone(),
                name: setting.name.clone(),
                scope: setting.scope,
                shown: setting.display(&value),
                saved: is_saved && value != setting.default,
                toggle: setting.kind == Kind::Toggle,
                value,
            }
        })
        .collect();
    let selection = studio.editing.core.selection().clone();
    egui::ScrollArea::vertical()
        .id_salt("cvars")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            widgets::section(ui, &format!("SETTINGS THE ENGINE READS ({})", lines.len()));
            ui.add_space(2.0);
            if lines.is_empty() {
                widgets::text(ui, "No setting matches.", size::SMALL, p.text3);
            }
            for line in &lines {
                let item = SelectionItem::setting(line.key.clone(), None);
                let selected = selection.contains(&item);
                let (rect, response) = widgets::row(ui, 40.0, selected);
                let painter = ui.painter();
                let value_width = painter
                    .layout_no_wrap(
                        line.shown.clone(),
                        theme::body(size::SMALL),
                        p.text2,
                    )
                    .size()
                    .x
                    .min(rect.width() * 0.45);
                let name_width = (rect.width() - value_width - 34.0).max(40.0);
                widgets::paint_truncated(
                    painter,
                    pos2(rect.left() + 10.0, rect.top() + 4.0),
                    &line.name,
                    theme::body(size::SMALL + 0.5),
                    p.text,
                    name_width,
                );
                widgets::paint_truncated(
                    painter,
                    pos2(rect.left() + 10.0, rect.top() + 22.0),
                    &format!("{} \u{b7} {}", line.key, line.scope.label()),
                    theme::mono(size::TINY),
                    p.text3,
                    name_width,
                );
                painter.text(
                    pos2(rect.right() - 10.0, rect.center().y),
                    Align2::RIGHT_CENTER,
                    &line.shown,
                    theme::body(size::SMALL),
                    if line.saved { p.accent } else { p.text2 },
                );
                let response = response.on_hover_text(if line.toggle {
                    "Click to inspect, Ctrl click to add to the selection, double click to switch"
                } else {
                    "Click to inspect, Ctrl click to add to the selection"
                });
                if response.double_clicked() && line.toggle {
                    let on = line.value.as_bool().unwrap_or(false);
                    studio.run(Command::Edit(
                        "settings.set".into(),
                        json!({"key": line.key, "value": !on, "label": format!("Set {}", line.name)}),
                    ));
                } else if response.clicked() {
                    let ctrl = ui.input(|i| i.modifiers.command);
                    let args = json!(if ctrl { json!({"item": item}) } else { json!({"items": [item]}) });
                    let id = if ctrl { "selection.toggle" } else { "selection.set" };
                    studio.run(Command::Edit(id.into(), args));
                }
            }
            ui.add_space(14.0);
            widgets::section(ui, "CVARS");
            ui.add_space(2.0);
            widgets::paragraph(
                ui,
                "Cvars belong to a running game session. They are listed here once Play runs the game inside the studio.",
                p.text3,
            );
        });
}
