//! The inspector for level actors: name, folder and parent, then each component's fields, the
//! transform first. With several actors selected it shows the components they share, and an
//! edit sets all of them in one undo step.

use egui::Ui;
use mer_editor_core::TxTarget;
use mer_editor_world::{edit, guid_text, Actor, WorldEdit, TRANSFORM};
use serde_json::json;

use crate::icons::Icon;
use crate::studio::{Command, Studio};
use crate::widgets::{self, Tone};

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let guids = crate::pages::world::selected_actors(studio);
    let Some(level) = studio.world.level.as_ref() else {
        super::heading(ui, "Actor", "No level open");
        widgets::paragraph(ui, "Open the actor's level in World to edit it.", p.text3);
        return;
    };
    let actors: Vec<Actor> = guids
        .iter()
        .filter_map(|g| level.doc.actor(*g).cloned())
        .collect();
    if actors.is_empty() {
        super::heading(ui, "Actor", "Not in the open level");
        widgets::paragraph(
            ui,
            "The selected actors are not in the level open in World.",
            p.text3,
        );
        return;
    }
    let guids: Vec<u64> = actors.iter().map(|a| a.guid).collect();
    let locked = guids.iter().any(|g| level.locked.contains(g));
    let mut planned: Option<WorldEdit> = None;
    if let [actor] = actors.as_slice() {
        super::heading(
            ui,
            &actor.name,
            &format!("{} · {}", actor.type_name(), guid_text(actor.guid)),
        );
        planned = names(ui, studio, actor);
    } else {
        super::heading(
            ui,
            &format!("{} actors", actors.len()),
            "An edit sets all of them, in one undo step",
        );
    }
    if locked {
        widgets::paragraph(
            ui,
            "Locked in the outliner: unlock it there to move it in the viewport. Fields here still edit.",
            p.text3,
        );
    }
    let Some(level) = studio.world.level.as_ref() else {
        return;
    };
    let registry = level.doc.registry.clone();
    // Components every selected actor has, the transform first, then by name.
    let mut shared: Vec<String> = actors[0]
        .components
        .keys()
        .filter(|name| actors.iter().all(|a| a.components.contains_key(*name)))
        .cloned()
        .collect();
    shared.sort_by_key(|name| (name != TRANSFORM, name.clone()));
    let scope = format!("{guids:?}");
    for name in &shared {
        ui.add_space(10.0);
        let ty = registry.get(name);
        let label = ty.map_or(name.as_str(), |t| t.label.as_str()).to_string();
        let mut remove = false;
        ui.horizontal(|ui| {
            widgets::section(ui, &label.to_uppercase());
            if name != TRANSFORM {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    remove =
                        widgets::icon_button(ui, Icon::Close, &format!("Remove {label}")).clicked();
                });
            }
        });
        if remove {
            let mut e = WorldEdit::new(format!("Remove {label}"));
            for g in &guids {
                e.set.push((*g, name.clone(), mer_reflect::Value::Unit));
            }
            planned = Some(e);
            continue;
        }
        let values: Vec<mer_reflect::Value> = actors
            .iter()
            .filter_map(|a| a.components.get(name).cloned())
            .collect();
        let Some(ty) = ty else {
            widgets::paragraph(
                ui,
                "A component type the studio does not know. It is kept as it is in the file.",
                p.text3,
            );
            if let Some(value) = values.first() {
                widgets::paragraph(ui, &mer_editor_world::ron_value::write(value), p.text2);
            }
            continue;
        };
        let edits =
            super::inspector::draw_rows(ui, studio, &ty.schema, &values, &format!("{scope}{name}"));
        let targets: Vec<TxTarget> = guids
            .iter()
            .map(|g| TxTarget::Entity {
                entity: *g,
                component: name.clone(),
            })
            .collect();
        for edit in edits {
            studio.run(Command::Edit(
                "inspector.set".into(),
                json!({
                    "targets": targets,
                    "path": edit.path,
                    "value": edit.value,
                    "label": format!("Set {label}"),
                    "merge": edit.merge,
                }),
            ));
        }
    }
    // Types not on every selected actor.
    let missing: Vec<(String, String, mer_reflect::Value)> = registry
        .types()
        .filter(|t| !shared.contains(&t.name))
        .map(|t| (t.name.clone(), t.label.clone(), t.default.clone()))
        .collect();
    if !missing.is_empty() {
        ui.add_space(12.0);
        let response = widgets::button(ui, Tone::Secondary, Some(Icon::Plus), "Add component");
        egui::Popup::menu(&response).show(|ui| {
            for (name, label, default) in &missing {
                if ui.button(label).clicked() {
                    let mut e = WorldEdit::new(format!("Add {label}"));
                    for actor in &actors {
                        if !actor.components.contains_key(name) {
                            e.set.push((actor.guid, name.clone(), default.clone()));
                        }
                    }
                    planned = Some(e);
                }
            }
        });
    }
    if let Some(planned) = planned {
        crate::pages::world::apply(studio, Some(ui.ctx()), planned);
    }
}

/// Name and folder fields for one actor, applied when the field loses focus.
fn names(ui: &mut Ui, studio: &mut Studio, actor: &Actor) -> Option<WorldEdit> {
    let p = studio.palette;
    let level = studio.world.level.as_ref()?;
    let mut planned = None;
    let mut problem = None;
    ui.add_space(6.0);
    for (label, current, is_name) in [
        ("Name", actor.name.clone(), true),
        ("Folder", actor.folder.clone(), false),
    ] {
        let id = egui::Id::new(("actor-field", actor.guid, label));
        let mut text = ui
            .data(|d| d.get_temp::<String>(id))
            .unwrap_or_else(|| current.clone());
        let response = ui
            .horizontal(|ui| {
                widgets::cell(
                    ui,
                    label,
                    70.0,
                    crate::theme::body(crate::theme::size::SMALL),
                    p.text2,
                );
                ui.add(
                    egui::TextEdit::singleline(&mut text)
                        .desired_width(f32::INFINITY)
                        .hint_text(if is_name { "Actor" } else { "No folder" }),
                )
            })
            .inner;
        if response.has_focus() {
            ui.data_mut(|d| d.insert_temp(id, text.clone()));
        } else {
            ui.data_mut(|d| d.remove::<String>(id));
        }
        if response.lost_focus() && text.trim() != current {
            let text = text.trim().to_string();
            let meta = if is_name {
                edit::set_meta(&level.doc, actor.guid, Some(&text), None, None)
            } else {
                edit::set_meta(&level.doc, actor.guid, None, None, Some(&text))
            };
            match meta {
                Ok(e) => planned = Some(e),
                Err(error) => problem = Some(error.to_string()),
            }
        }
    }
    let parent = actor.parent.and_then(|g| level.doc.actor(g)).map_or_else(
        || "None: at the level's top".to_string(),
        |a| a.name.clone(),
    );
    widgets::fact(ui, "Parent", &parent);
    if let Some(member) = actor.member {
        let root = level
            .doc
            .actor(member.root)
            .map_or_else(|| guid_text(member.root), |a| a.name.clone());
        widgets::fact(ui, "Prefab part of", &root);
    }
    if let Some(link) = &actor.prefab {
        widgets::fact(ui, "Prefab", &link.path);
    }
    if let Some(problem) = problem {
        studio.toast(problem);
    }
    planned
}
