//! The inspector: what is selected, drawn from its reflected value and schema.
//!
//! Rows come from `euc_editor_core::inspect`: numbers with their range and unit, toggles,
//! text, choices, three-number vectors, colours, nested groups and lists. With several
//! settings of one kind selected, a value that differs shows `—`, and an edit writes the same
//! value to all of them in one undo step (`inspector.set`). A value outside the field's rules
//! is refused with the reason under the field. It is never clamped.

use std::collections::BTreeMap;

use egui::{vec2, Color32, RichText, Sense, Ui};
use euc_editor_core::inspect::{
    self, display, parse_number, rows, setting_blocked, setting_schema, setting_to_value,
    FieldKind, FieldSchema, Row, Shown,
};
use euc_editor_core::{SelectionItem, TxTarget};
use euc_reflect::settings::Scope;
use euc_reflect::Value;
use serde_json::{json, Value as Json};

use crate::icons::Icon;
use crate::studio::{Command, Studio};
use crate::theme::{self, size};
use crate::widgets::{self, Tone};

/// What the inspector keeps between frames: text being typed, and why a value was refused.
#[derive(Default)]
pub struct State {
    drafts: BTreeMap<String, String>,
    errors: BTreeMap<String, String>,
}

/// One edit the person made this frame.
pub(crate) struct Edit {
    pub(crate) path: String,
    pub(crate) value: Json,
    /// Part of a slider drag.
    pub(crate) merge: bool,
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let selection = studio.editing.core.selection().clone();
    if selection.is_empty() {
        widgets::empty_state(
            ui,
            Icon::Cursor,
            "Nothing selected",
            "Pick an actor in the viewport or the outliner, an asset in Content, or a setting in Cvars. Ctrl click selects several to edit together.",
        );
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("inspector")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let settings: Vec<(String, Option<String>)> = selection
                .items()
                .iter()
                .filter_map(|item| match item {
                    SelectionItem::Setting { key, game } => Some((key.clone(), game.clone())),
                    _ => None,
                })
                .collect();
            if settings.len() == selection.len() {
                settings_inspector(ui, studio, &settings);
                return;
            }
            match selection.primary() {
                Some(SelectionItem::Asset { path }) => asset(ui, studio, &path.clone()),
                Some(SelectionItem::Entity { .. }) => super::actor::show(ui, studio),
                Some(other) => {
                    super::heading(ui, "Inspector", other.kind());
                    widgets::paragraph(
                        ui,
                        "The studio cannot show this kind of item yet. Entities, graph nodes and keyframes arrive with levels and their editors.",
                        studio.palette.text3,
                    );
                }
                None => {}
            }
        });
}

/// The value a setting has now: saved, or its default.
fn effective(studio: &Studio, key: &str, game: Option<&str>) -> Option<Value> {
    let setting = studio.project.settings.setting(key)?;
    if setting.scope == Scope::Studio {
        return crate::editing::studio_value(&studio.settings, key).map(|v| setting_to_value(&v));
    }
    let saved = studio.project.saved_values(game);
    Some(setting_to_value(saved.get(key).unwrap_or(&setting.default)))
}

fn settings_inspector(ui: &mut Ui, studio: &mut Studio, keys: &[(String, Option<String>)]) {
    let p = studio.palette;
    let mut schemas: Vec<FieldSchema> = Vec::new();
    let mut values: Vec<Value> = Vec::new();
    let mut targets: Vec<TxTarget> = Vec::new();
    for (key, game) in keys {
        let Some(setting) = studio.project.settings.setting(key) else {
            continue;
        };
        let game = game.clone().or_else(|| {
            (setting.scope == Scope::Game)
                .then(|| studio.game().map(str::to_string))
                .flatten()
        });
        let blocked = setting_blocked(setting).or_else(|| {
            (setting.scope == Scope::Game && game.is_none())
                .then(|| "Add a game under engine/games to save game settings.".to_string())
        });
        schemas.push(setting_schema(setting, blocked));
        values.push(effective(studio, key, game.as_deref()).unwrap_or(Value::Unit));
        targets.push(TxTarget::setting(key.clone(), game));
    }
    let Some(first) = schemas.first().cloned() else {
        widgets::empty_state(
            ui,
            Icon::Settings,
            "Setting not found",
            "The selected setting is no longer in the catalogue.",
        );
        return;
    };
    if schemas.len() == 1 {
        super::heading(ui, &first.label, keys[0].0.as_str());
        if !first.help.is_empty() {
            widgets::paragraph(ui, &first.help, p.text2);
            ui.add_space(8.0);
        }
    } else {
        super::heading(
            ui,
            &format!("{} settings", schemas.len()),
            "An edit sets all of them, in one undo step",
        );
    }
    let Some(shared) = shared_kind(&schemas) else {
        widgets::paragraph(
            ui,
            "These settings hold different kinds of value, or ranges that do not overlap. Select settings of one kind to edit them together.",
            p.text3,
        );
        for schema in &schemas {
            widgets::fact(ui, &schema.label, &schema.name);
        }
        return;
    };
    // Several settings: one row, labelled for all of them, within the range they share.
    let mut schema = first.clone();
    schema.kind = shared;
    if schemas.len() > 1 {
        schema.label = "Value".into();
        schema.help.clear();
        schema.read_only = schemas.iter().find_map(|s| s.read_only.clone());
    }
    let label = if schemas.len() == 1 {
        format!("Set {}", first.label)
    } else {
        format!("Set {} settings", schemas.len())
    };
    let edits = draw_rows(ui, studio, &schema, &values, &format!("{targets:?}"));
    for edit in edits {
        studio.run(Command::Edit(
            "inspector.set".into(),
            json!({
                "targets": targets,
                "path": edit.path,
                "value": edit.value,
                "label": label,
                "merge": edit.merge,
            }),
        ));
    }
    ui.add_space(12.0);
    if schemas.len() == 1 && first.read_only.is_none() {
        let key = keys[0].0.clone();
        if widgets::button(ui, Tone::Ghost, Some(Icon::Refresh), "Reset to default")
            .on_hover_text("Saves nothing: the setting goes back to its default. Ctrl Z brings your value back.")
            .clicked()
        {
            let mut args = json!({"key": key, "label": format!("Reset {}", first.label)});
            if let Some(game) = targets[0].clone().game() {
                args["game"] = game.into();
            }
            studio.run(Command::Edit("settings.reset".into(), args));
        }
    } else if schemas.len() > 1 {
        widgets::section(ui, "SELECTED");
        ui.add_space(2.0);
        for (schema, value) in schemas.iter().zip(&values) {
            widgets::fact(ui, &schema.label, &display(&schema.kind, value));
        }
    }
}

/// The kind several fields share: the same kind, with numbers limited to the range all of
/// them accept and a unit only when they agree. `None` when the kinds differ or the ranges do
/// not overlap.
fn shared_kind(schemas: &[FieldSchema]) -> Option<FieldKind> {
    fn agree(units: Vec<&Option<String>>) -> Option<String> {
        let first = units.first().and_then(|unit| (*unit).clone());
        units
            .iter()
            .all(|u| **u == first)
            .then_some(first)
            .flatten()
    }
    let first = &schemas.first()?.kind;
    match first {
        FieldKind::Int { .. } => {
            let mut lo: Option<i64> = None;
            let mut hi: Option<i64> = None;
            let mut units = Vec::new();
            for schema in schemas {
                let FieldKind::Int { min, max, unit } = &schema.kind else {
                    return None;
                };
                lo = lo.max(*min);
                hi = match (hi, max) {
                    (Some(a), Some(b)) => Some(a.min(*b)),
                    (a, b) => a.or(*b),
                };
                units.push(unit);
            }
            if let (Some(lo), Some(hi)) = (lo, hi) {
                if lo > hi {
                    return None;
                }
            }
            Some(FieldKind::Int {
                min: lo,
                max: hi,
                unit: agree(units),
            })
        }
        FieldKind::Float { .. } => {
            let mut lo: Option<f64> = None;
            let mut hi: Option<f64> = None;
            let mut units = Vec::new();
            for schema in schemas {
                let FieldKind::Float { min, max, unit } = &schema.kind else {
                    return None;
                };
                lo = match (lo, min) {
                    (Some(a), Some(b)) => Some(a.max(*b)),
                    (a, b) => a.or(*b),
                };
                hi = match (hi, max) {
                    (Some(a), Some(b)) => Some(a.min(*b)),
                    (a, b) => a.or(*b),
                };
                units.push(unit);
            }
            if let (Some(lo), Some(hi)) = (lo, hi) {
                if lo > hi {
                    return None;
                }
            }
            Some(FieldKind::Float {
                min: lo,
                max: hi,
                unit: agree(units),
            })
        }
        kind => schemas
            .iter()
            .all(|schema| schema.kind == *kind)
            .then(|| kind.clone()),
    }
}

fn kind_name(kind: euc_asset_pipeline::AssetKind) -> &'static str {
    use euc_asset_pipeline::AssetKind;
    match kind {
        AssetKind::Mesh => "Mesh",
        AssetKind::Image => "Image",
        AssetKind::Audio => "Audio",
        AssetKind::Data => "Data",
    }
}

trait TargetGame {
    fn game(self) -> Option<String>;
}

impl TargetGame for TxTarget {
    fn game(self) -> Option<String> {
        match self {
            TxTarget::Setting { game, .. } => game,
            _ => None,
        }
    }
}

/// Facts about an asset, drawn as read-only fields; a mesh adds its size and bounds.
fn asset(ui: &mut Ui, studio: &mut Studio, path: &str) {
    let Some(found) = studio.project.assets.iter().find(|a| a.path == path) else {
        widgets::empty_state(
            ui,
            Icon::Content,
            "Asset not found",
            "It was moved or deleted since it was selected.",
        );
        return;
    };
    let kind = found.kind;
    let bytes = found.bytes;
    let modified = found
        .modified
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|since| widgets::ago(since.as_millis() as u64))
        .unwrap_or_else(|| "unknown".into());
    let why = "Read from the file. Editing asset metadata waits for the asset database.";
    let text = |name: &str, label: &str| {
        FieldSchema::new(name, label, FieldKind::Text { multiline: false }).read_only(why)
    };
    let mut fields = vec![
        text("path", "File"),
        text("kind", "Kind"),
        FieldSchema::new(
            "bytes",
            "Size",
            FieldKind::Int {
                min: None,
                max: None,
                unit: Some("bytes".into()),
            },
        )
        .read_only(why),
        text("modified", "Changed"),
    ];
    let mut value_fields = vec![
        ("path".to_string(), Value::Str(path.to_string())),
        ("kind".to_string(), Value::Str(kind_name(kind).to_string())),
        ("bytes".to_string(), Value::I64(bytes as i64)),
        ("modified".to_string(), Value::Str(modified)),
    ];
    let root = studio.root().clone();
    let mesh = if studio.world.path.as_deref() == Some(path) {
        studio.world.mesh(&root).cloned()
    } else {
        None
    };
    if let Some(mesh) = &mesh {
        let vec3 = |v: [f32; 3]| Value::List(v.iter().map(|c| Value::F32(*c)).collect());
        let metres = FieldKind::Vec3 {
            unit: Some("m".into()),
        };
        fields.push(
            FieldSchema::new(
                "vertices",
                "Vertices",
                FieldKind::Int {
                    min: None,
                    max: None,
                    unit: None,
                },
            )
            .read_only(why),
        );
        fields.push(
            FieldSchema::new(
                "triangles",
                "Triangles",
                FieldKind::Int {
                    min: None,
                    max: None,
                    unit: None,
                },
            )
            .read_only(why),
        );
        value_fields.push(("vertices".into(), Value::I64(mesh.vertices as i64)));
        value_fields.push(("triangles".into(), Value::I64(mesh.triangles as i64)));
        if let (Some(size), Some((min, max))) = (mesh.size(), mesh.bounds) {
            fields.push(
                FieldSchema::new("measures", "Measures", FieldKind::Text { multiline: false })
                    .read_only(why),
            );
            fields.push(FieldSchema::new("size", "Real size", metres.clone()).read_only(why));
            fields.push(
                FieldSchema::new(
                    "bounds",
                    "Bounds",
                    FieldKind::Struct(vec![
                        FieldSchema::new("min", "Lowest corner", metres.clone()).read_only(why),
                        FieldSchema::new("max", "Highest corner", metres).read_only(why),
                    ]),
                )
                .read_only(why),
            );
            value_fields.push((
                "measures".into(),
                Value::Str(crate::viewport::size_words(size)),
            ));
            value_fields.push(("size".into(), vec3(size)));
            value_fields.push((
                "bounds".into(),
                Value::Struct {
                    name: "Bounds".into(),
                    fields: vec![("min".into(), vec3(min)), ("max".into(), vec3(max))],
                },
            ));
        }
    }
    let name = path.rsplit('/').next().unwrap_or(path).to_string();
    super::heading(ui, &name, kind_name(kind));
    let schema = FieldSchema::new("", "Asset", FieldKind::Struct(fields)).read_only(why);
    let value = Value::Struct {
        name: "Asset".into(),
        fields: value_fields,
    };
    draw_rows(ui, studio, &schema, &[value], path);
    if mesh.is_some() {
        ui.add_space(10.0);
        crate::pages::world::view_facts(ui, studio);
    }
    ui.add_space(12.0);
    ui.horizontal_wrapped(|ui| {
        if widgets::button(ui, Tone::Secondary, Some(Icon::Content), "Open in Content").clicked() {
            studio.run(Command::OpenAsset(path.to_string()));
        }
        if widgets::button(ui, Tone::Ghost, Some(Icon::Agents), "Ask for a change").clicked() {
            crate::pages::content::ask_for_change(ui.ctx(), studio, path);
        }
    });
}

/// Draws the rows for `schema` over `values` and returns the edits made. `scope` keeps typed
/// text apart between selections.
pub(crate) fn draw_rows(
    ui: &mut Ui,
    studio: &mut Studio,
    schema: &FieldSchema,
    values: &[Value],
    scope: &str,
) -> Vec<Edit> {
    let mut edits = Vec::new();
    for row in rows(schema, values) {
        let indent = row.depth as f32 * 14.0;
        if row.heading {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(indent);
                widgets::section(ui, &row.schema.label.to_uppercase());
            });
            continue;
        }
        let key = format!("{scope}{}", row.path);
        let label_width = (ui.available_width() * 0.36).clamp(70.0, 120.0);
        ui.horizontal(|ui| {
            ui.set_min_height(28.0);
            ui.add_space(indent);
            let p = studio.palette;
            widgets::cell(
                ui,
                &row.schema.label,
                label_width - indent,
                theme::body(size::SMALL),
                p.text2,
            );
            if let Some(edit) = field(ui, studio, &row, &key) {
                edits.push(edit);
            }
        });
        if let Some(error) = studio.panels.inspector.errors.get(&key) {
            let p = studio.palette;
            ui.horizontal(|ui| {
                ui.add_space(label_width + 4.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(error)
                            .color(p.danger)
                            .font(theme::body(size::SMALL)),
                    )
                    .wrap(),
                );
            });
        }
    }
    edits
}

const MIXED: &str = "\u{2014}";

/// One field's control. Returns an edit when the person changed the value.
fn field(ui: &mut Ui, studio: &mut Studio, row: &Row, key: &str) -> Option<Edit> {
    let p = studio.palette;
    let path = row.path.to_string();
    let shown = row.shown.value().cloned();
    if let Some(why) = &row.schema.read_only {
        let text = shown
            .as_ref()
            .map_or(MIXED.to_string(), |v| display(&row.schema.kind, v));
        match (&row.schema.kind, &shown) {
            (FieldKind::Vec3 { .. }, Some(Value::List(items))) => {
                let count = items.len().max(1) as f32;
                let gap = ui.spacing().item_spacing.x;
                let reserve = if matches!(&row.schema.kind, FieldKind::Vec3 { unit: Some(_) }) {
                    24.0
                } else {
                    0.0
                };
                let width =
                    ((ui.available_width() - reserve - gap * count) / count).clamp(28.0, 58.0);
                for item in items {
                    let part = item
                        .as_f64()
                        .map_or("?".into(), euc_reflect::settings::trim_float);
                    widgets::value_box(ui, &part, width).on_hover_text(why);
                }
                if let FieldKind::Vec3 { unit: Some(unit) } = &row.schema.kind {
                    widgets::text(ui, unit, size::SMALL, p.text3);
                }
            }
            (FieldKind::Color { .. }, Some(value)) => {
                swatch(ui, value);
                widgets::text(ui, &text, size::SMALL, p.text2).on_hover_text(why);
            }
            _ => {
                ui.add(
                    egui::Label::new(
                        RichText::new(text)
                            .font(theme::body(size::SMALL + 0.5))
                            .color(p.text),
                    )
                    .wrap(),
                )
                .on_hover_text(why);
            }
        }
        return None;
    }
    let edit = |value: Json, merge: bool| {
        Some(Edit {
            path: path.clone(),
            value,
            merge,
        })
    };
    match &row.schema.kind {
        FieldKind::Bool => {
            let mut on = matches!(shown, Some(Value::Bool(true)));
            let response = widgets::switch(ui, &mut on);
            if row.shown == Shown::Mixed {
                widgets::text(ui, MIXED, size::SMALL, p.text3);
            }
            if response.changed() {
                return edit(json!(on), false);
            }
        }
        FieldKind::Choice(options) => {
            let current = shown
                .as_ref()
                .map_or(MIXED.to_string(), |v| display(&row.schema.kind, v));
            let mut picked = None;
            egui::ComboBox::from_id_salt(("inspector_choice", key))
                .selected_text(current)
                .width(ui.available_width().clamp(80.0, 180.0))
                .show_ui(ui, |ui| {
                    for option in options {
                        let selected = matches!(&shown, Some(Value::Str(v)) if *v == option.value);
                        let response = ui.add_enabled(
                            option.disabled.is_none(),
                            egui::Button::selectable(selected, &option.label),
                        );
                        let response = match &option.disabled {
                            Some(why) => response.on_disabled_hover_text(why),
                            None => response,
                        };
                        if response.clicked() && !selected {
                            picked = Some(option.value.clone());
                        }
                    }
                });
            if let Some(value) = picked {
                return edit(json!(value), false);
            }
        }
        FieldKind::Int { unit, .. } | FieldKind::Float { unit, .. } => {
            let whole = matches!(row.schema.kind, FieldKind::Int { .. });
            let (min, max) = match &row.schema.kind {
                FieldKind::Int { min, max, .. } => (min.map(|m| m as f64), max.map(|m| m as f64)),
                FieldKind::Float { min, max, .. } => (*min, *max),
                _ => (None, None),
            };
            let mut slid = None;
            if let (Some(lo), Some(hi), Some(now)) =
                (min, max, shown.as_ref().and_then(Value::as_f64))
            {
                let mut at = now;
                let response = ui.add_sized(
                    vec2((ui.available_width() - 90.0).clamp(40.0, 120.0), 20.0),
                    if whole {
                        egui::Slider::new(&mut at, lo..=hi)
                            .show_value(false)
                            .integer()
                    } else {
                        egui::Slider::new(&mut at, lo..=hi).show_value(false)
                    },
                );
                if response.changed() && at != now {
                    slid = Some(at);
                }
            }
            if let Some(at) = slid {
                studio.panels.inspector.errors.remove(key);
                studio.panels.inspector.drafts.remove(key);
                let value = if whole {
                    json!(at.round() as i64)
                } else {
                    json!(at)
                };
                return edit(value, true);
            }
            let unit = unit.clone();
            let now_text = shown
                .as_ref()
                .and_then(Value::as_f64)
                .map(euc_reflect::settings::trim_float)
                .unwrap_or_default();
            let draft = studio
                .panels
                .inspector
                .drafts
                .entry(key.to_string())
                .or_insert_with(|| now_text.clone());
            let response = ui.add(
                egui::TextEdit::singleline(draft)
                    .desired_width(52.0)
                    .hint_text(if row.shown == Shown::Mixed { MIXED } else { "" }),
            );
            if let Some(unit) = &unit {
                widgets::text(ui, unit, size::SMALL, p.text3);
            }
            if !response.has_focus() && !response.lost_focus() && *draft != now_text {
                // Not being typed in: show the value as it is now.
                *draft = now_text.clone();
            }
            if response.lost_focus() && *draft != now_text {
                let typed = draft.clone();
                match parse_number(&typed, unit.as_deref()) {
                    Err(why) => {
                        studio.panels.inspector.errors.insert(key.to_string(), why);
                    }
                    Ok(number) => {
                        let value = if whole && number.fract() == 0.0 {
                            Value::I64(number as i64)
                        } else {
                            Value::F64(number)
                        };
                        match inspect::validate(&row.schema.kind, &value) {
                            Err(why) => {
                                studio.panels.inspector.errors.insert(key.to_string(), why);
                            }
                            Ok(()) => {
                                studio.panels.inspector.errors.remove(key);
                                let json = if whole {
                                    json!(number as i64)
                                } else {
                                    json!(number)
                                };
                                return edit(json, false);
                            }
                        }
                    }
                }
            }
        }
        FieldKind::Text { .. } => {
            let now_text = match &shown {
                Some(Value::Str(text)) => text.clone(),
                _ => String::new(),
            };
            let draft = studio
                .panels
                .inspector
                .drafts
                .entry(key.to_string())
                .or_insert_with(|| now_text.clone());
            let response = ui.add(
                egui::TextEdit::singleline(draft)
                    .desired_width(ui.available_width().clamp(80.0, 180.0))
                    .hint_text(if row.shown == Shown::Mixed {
                        MIXED
                    } else {
                        "not set"
                    }),
            );
            if !response.has_focus() && !response.lost_focus() && *draft != now_text {
                *draft = now_text.clone();
            }
            if response.lost_focus() && *draft != now_text {
                return edit(json!(draft.clone()), false);
            }
        }
        FieldKind::Vec3 { .. } | FieldKind::Color { .. } => {
            let Some(Value::List(items)) = &shown else {
                widgets::text(ui, MIXED, size::SMALL, p.text3);
                return None;
            };
            if matches!(row.schema.kind, FieldKind::Color { .. }) {
                swatch(ui, &Value::List(items.clone()));
            }
            let mut parts: Vec<f64> = items
                .iter()
                .map(|v| v.as_f64().unwrap_or_default())
                .collect();
            let mut changed = false;
            let count = parts.len().max(1) as f32;
            let gap = ui.spacing().item_spacing.x;
            let width = ((ui.available_width() - gap * (count - 1.0)) / count).clamp(28.0, 64.0);
            // Narrow columns: let each field shrink to its share instead of its usual minimum.
            ui.spacing_mut().interact_size.x = ui.spacing().interact_size.x.min(width);
            ui.spacing_mut().button_padding.x = ui.spacing().button_padding.x.min(3.0);
            for part in &mut parts {
                changed |= ui
                    .add_sized(
                        vec2(width, 20.0),
                        // Three places (a millimetre) keep three fields inside a narrow column.
                        egui::DragValue::new(part).speed(0.01).max_decimals(3),
                    )
                    .changed();
            }
            if changed {
                let value = Value::List(parts.iter().map(|v| Value::F64(*v)).collect());
                match inspect::validate(&row.schema.kind, &value) {
                    Ok(()) => return edit(json!(parts), true),
                    Err(why) => {
                        studio.panels.inspector.errors.insert(key.to_string(), why);
                    }
                }
            }
        }
        FieldKind::Struct(_) | FieldKind::List(_) => {
            let text = shown
                .as_ref()
                .map_or(MIXED.to_string(), |v| display(&row.schema.kind, v));
            widgets::text(ui, &text, size::SMALL, p.text3);
        }
    }
    None
}

/// A colour swatch for an RGB or RGBA value in linear 0 to 1.
fn swatch(ui: &mut Ui, value: &Value) {
    let Value::List(items) = value else {
        return;
    };
    let c: Vec<f32> = items
        .iter()
        .map(|v| v.as_f64().unwrap_or_default() as f32)
        .collect();
    let color = egui::Rgba::from_rgba_unmultiplied(
        c.first().copied().unwrap_or(0.0).min(1.0),
        c.get(1).copied().unwrap_or(0.0).min(1.0),
        c.get(2).copied().unwrap_or(0.0).min(1.0),
        c.get(3).copied().unwrap_or(1.0),
    );
    let (rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
    ui.painter().rect_filled(rect, 4, Color32::from(color));
}
