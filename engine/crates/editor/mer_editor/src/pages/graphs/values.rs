//! Editors for node parameters and pin defaults, by the kind of value they hold.

use egui::{DragValue, Ui};
use mer_reflect::Value;

use crate::theme::{self, size};
use crate::widgets;

/// True for a list of two to four numbers: a vector or a colour.
fn numbers(items: &[Value]) -> bool {
    (2..=4).contains(&items.len()) && items.iter().all(|item| item.as_f64().is_some())
}

fn looks_like_colour(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["colour", "color", "tint", "albedo", "emissive"]
        .iter()
        .any(|word| name.contains(word))
}

fn number(ui: &mut Ui, value: &mut Value) -> bool {
    match value {
        Value::I32(v) => ui.add(DragValue::new(v).speed(0.1)).changed(),
        Value::I64(v) => ui.add(DragValue::new(v).speed(0.1)).changed(),
        Value::F32(v) => ui
            .add(DragValue::new(v).speed(0.01).max_decimals(4))
            .changed(),
        Value::F64(v) => ui
            .add(DragValue::new(v).speed(0.01).max_decimals(4))
            .changed(),
        _ => false,
    }
}

fn as_f32(value: &Value) -> f32 {
    value.as_f64().unwrap_or(0.0) as f32
}

fn set_f32(value: &mut Value, to: f32) {
    *value = match value {
        Value::F64(_) => Value::F64(f64::from(to)),
        Value::I32(_) => Value::I32(to.round() as i32),
        Value::I64(_) => Value::I64(to.round() as i64),
        _ => Value::F32(to),
    };
}

/// Draws an editor for `value`, named `name`, and returns true when the person changed it.
/// `choices` turns text and enum values into a drop-down.
pub fn edit(ui: &mut Ui, id: egui::Id, name: &str, value: &mut Value, choices: &[String]) -> bool {
    let p = theme::palette(ui.ctx());
    match value {
        Value::Bool(on) => widgets::switch(ui, on).changed(),
        Value::I32(_) | Value::I64(_) | Value::F32(_) | Value::F64(_) => number(ui, value),
        Value::Str(text) if !choices.is_empty() => pick(ui, id, text, choices),
        Value::Str(text) => ui
            .add(egui::TextEdit::singleline(text).desired_width(150.0))
            .changed(),
        Value::Enum { variant, payload } if matches!(**payload, Value::Unit) => {
            if choices.is_empty() {
                ui.add(egui::TextEdit::singleline(variant).desired_width(150.0))
                    .changed()
            } else {
                pick(ui, id, variant, choices)
            }
        }
        Value::List(items) if numbers(items) => {
            let mut changed = false;
            if looks_like_colour(name) && items.len() >= 3 {
                let mut rgba = [
                    as_f32(&items[0]),
                    as_f32(&items[1]),
                    as_f32(&items[2]),
                    items.get(3).map_or(1.0, as_f32),
                ];
                let edited = if items.len() == 4 {
                    ui.color_edit_button_rgba_unmultiplied(&mut rgba).changed()
                } else {
                    let mut rgb = [rgba[0], rgba[1], rgba[2]];
                    let edited = ui.color_edit_button_rgb(&mut rgb).changed();
                    rgba[..3].copy_from_slice(&rgb);
                    edited
                };
                if edited {
                    for (item, to) in items.iter_mut().zip(rgba) {
                        set_f32(item, to);
                    }
                    changed = true;
                }
            }
            for item in items.iter_mut() {
                changed |= number(ui, item);
            }
            changed
        }
        Value::Struct { fields, .. } => {
            let mut changed = false;
            ui.vertical(|ui| {
                for (field, inner) in fields.iter_mut() {
                    ui.horizontal(|ui| {
                        widgets::text(ui, &field.replace('_', " "), size::SMALL, p.text2);
                        changed |= edit(ui, id.with(field.as_str()), field, inner, &[]);
                    });
                }
            });
            changed
        }
        Value::Unit => {
            widgets::text(ui, "none", size::SMALL, p.text3);
            false
        }
        other => {
            widgets::text(
                ui,
                &mer_editor_graph::geometry::value_text(other),
                size::SMALL,
                p.text2,
            );
            false
        }
    }
}

/// A choice as the drop-down shows it; an empty choice reads `none`.
fn shown(choice: &str) -> String {
    if choice.is_empty() {
        "none".into()
    } else {
        choice.replace('_', " ")
    }
}

fn pick(ui: &mut Ui, id: egui::Id, current: &mut String, choices: &[String]) -> bool {
    let mut changed = false;
    egui::ComboBox::from_id_salt(id)
        .selected_text(shown(current))
        .width(150.0)
        .show_ui(ui, |ui| {
            for choice in choices {
                if ui
                    .selectable_label(current == choice, shown(choice))
                    .clicked()
                    && current != choice
                {
                    *current = choice.clone();
                    changed = true;
                }
            }
        });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_keep_their_kind_when_set_from_a_colour_picker() {
        let mut value = Value::I32(3);
        set_f32(&mut value, 2.6);
        assert_eq!(value, Value::I32(3));
        let mut value = Value::F64(0.0);
        set_f32(&mut value, 0.5);
        assert_eq!(value, Value::F64(0.5));
        assert!(numbers(&[Value::F32(1.0), Value::I32(2)]));
        assert!(!numbers(&[Value::F32(1.0)]));
        assert!(looks_like_colour("base_colour"));
        assert!(!looks_like_colour("roughness"));
    }
}
