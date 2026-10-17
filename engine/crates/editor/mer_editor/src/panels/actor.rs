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
    if let Some(made) = prefab(ui, studio, &guids) {
        planned = Some(made);
    }
    if let Some(arranged) = arrange(ui, studio, &guids) {
        planned = Some(arranged);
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

/// Drop to floor, align and space, and grid arrays for the selection.
fn arrange(ui: &mut Ui, studio: &mut Studio, guids: &[u64]) -> Option<WorldEdit> {
    use mer_editor_world::placement::{self, Anchor};
    let level = studio.world.level.as_ref()?;
    let mut planned = None;
    let mut problem = None;
    ui.add_space(12.0);
    widgets::section(ui, "ARRANGE");
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        if widgets::button(ui, Tone::Secondary, None, "Drop to floor")
            .on_hover_text("Moves each straight down until its bottom rests on what is below it")
            .clicked()
        {
            let mut skip = std::collections::BTreeSet::new();
            let mut bottoms = std::collections::BTreeMap::new();
            for g in guids {
                skip.insert(*g);
                skip.extend(level.doc.descendants(*g));
                let lift =
                    mer_editor_world::overlay::local_bounds(&level.doc, *g, level.viewport())
                        .map_or(0.0, |(lo, _)| -lo.y * level.doc.world_xform(*g).scale.y);
                bottoms.insert(*g, lift);
            }
            if let Some(physics) = level.query_world(&skip) {
                planned = Some(placement::drop_to_floor(
                    &level.doc, &physics, guids, &bottoms,
                ));
            }
        }
    });
    if guids.len() > 1 {
        ui.add_space(4.0);
        for (axis, name) in ["X", "Y", "Z"].iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                widgets::cell(
                    ui,
                    &format!("Along {name}"),
                    70.0,
                    crate::theme::body(crate::theme::size::SMALL),
                    studio.palette.text2,
                );
                for (anchor, label, tip) in [
                    (Anchor::Min, "Min", "Line them up with the lowest"),
                    (Anchor::Centre, "Centre", "Line them up on the middle"),
                    (Anchor::Max, "Max", "Line them up with the highest"),
                    (
                        Anchor::Distribute,
                        "Space",
                        "Space them evenly between the two outermost",
                    ),
                ] {
                    if widgets::chip(ui, label, false).on_hover_text(tip).clicked() {
                        planned = Some(placement::align(&level.doc, guids, axis, anchor));
                    }
                }
            });
        }
    }
    // Grid array: copies along X, Y and Z, the selection being the first.
    let id = egui::Id::new("world-array-form");
    let mut form: ([usize; 3], [f64; 3]) = ui
        .data(|d| d.get_temp(id))
        .unwrap_or(([3, 1, 1], [2.0, 2.0, 2.0]));
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        widgets::cell(
            ui,
            "Grid array",
            70.0,
            crate::theme::body(crate::theme::size::SMALL),
            studio.palette.text2,
        );
        for (i, name) in ["X", "Y", "Z"].iter().enumerate() {
            ui.add(
                egui::DragValue::new(&mut form.0[i])
                    .range(1..=100)
                    .prefix(format!("{name} ×")),
            );
        }
        ui.add(
            egui::DragValue::new(&mut form.1[0])
                .range(0.0..=1000.0)
                .speed(0.05)
                .prefix("every ")
                .suffix(" m"),
        );
        form.1 = [form.1[0]; 3];
        let copies = form.0.iter().product::<usize>().saturating_sub(1);
        if widgets::button(ui, Tone::Secondary, None, &format!("Make {copies} copies")).clicked() {
            match placement::grid_array(&level.doc, guids, form.0, form.1) {
                Ok(e) => planned = Some(e),
                Err(error) => problem = Some(error.to_string()),
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(id, form));
    if let Some(problem) = problem {
        studio.toast(problem);
    }
    planned
}

/// Prefabs: make one from the selection; for an instance, edit it in place, apply its
/// overrides to the prefab, or break it.
fn prefab(ui: &mut Ui, studio: &mut Studio, guids: &[u64]) -> Option<WorldEdit> {
    let p = studio.palette;
    let level = studio.world.level.as_ref()?;
    let doc = &level.doc;
    // The instance the selection belongs to: an instance root, or the root of a part.
    let instance = match guids {
        [guid] => doc.actor(*guid).and_then(|a| match (&a.prefab, a.member) {
            (Some(link), _) => Some((a.guid, link.path.clone())),
            (None, Some(member)) => doc
                .actor(member.root)
                .and_then(|r| Some((r.guid, r.prefab.as_ref()?.path.clone()))),
            (None, None) => None,
        }),
        _ => None,
    };
    let mut planned = None;
    let mut problem = None;
    let mut open = None;
    ui.add_space(12.0);
    widgets::section(ui, "PREFAB");
    ui.add_space(4.0);
    if let Some((root, path)) = instance {
        let name = doc.actor(root).map_or_else(String::new, |a| a.name.clone());
        let overrides = match doc.peek_prefab(&path) {
            Ok(prefab) => mer_editor_world::prefab::overrides_of(&prefab, doc.parts_of(root)).len(),
            Err(error) => {
                widgets::paragraph(
                    ui,
                    &format!("Its prefab file cannot be read: {error}"),
                    p.danger,
                );
                return None;
            }
        };
        let text = match overrides {
            0 => format!("{name} matches its prefab."),
            1 => format!("{name} has 1 override, saved as a patch with the level."),
            n => format!("{name} has {n} overrides, saved as patches with the level."),
        };
        widgets::paragraph(ui, &text, p.text2);
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if level.open_prefab == Some(root) {
                if widgets::button(ui, Tone::Secondary, None, "Close prefab").clicked() {
                    open = Some(None);
                }
            } else if widgets::button(ui, Tone::Secondary, None, "Edit in place")
                .on_hover_text(
                    "Dims the rest of the level; clicks then pick the instance's parts one by one",
                )
                .clicked()
            {
                open = Some(Some(root));
            }
            ui.add_enabled_ui(overrides > 0, |ui| {
                let response = widgets::button(ui, Tone::Secondary, None, "Apply to prefab")
                    .on_hover_text("Writes this instance's overrides into the prefab file")
                    .on_disabled_hover_text("Nothing to apply: the instance matches its prefab");
                egui::Popup::menu(&response).show(|ui| {
                    ui.set_max_width(280.0);
                    match edit::prefab_apply(doc, root) {
                        Ok(apply) => {
                            // Other instances whose parts change, counted per cell.
                            let others: std::collections::BTreeSet<u64> = apply
                                .set
                                .iter()
                                .filter_map(|(g, _, _)| doc.actor(*g)?.member.map(|m| m.root))
                                .filter(|r| *r != root)
                                .collect();
                            let mut cells = std::collections::BTreeMap::<String, usize>::new();
                            for other in &others {
                                *cells.entry(doc.cell_of(*other).folder()).or_default() += 1;
                            }
                            let text = if others.is_empty() {
                                "No other instance in this level changes.".to_string()
                            } else {
                                let per: Vec<String> = cells
                                    .iter()
                                    .map(|(cell, n)| format!("cell {cell}: {n}"))
                                    .collect();
                                format!(
                                    "{} other instances in this level change ({}).",
                                    others.len(),
                                    per.join(", ")
                                )
                            };
                            widgets::paragraph(ui, &text, p.text2);
                            widgets::paragraph(ui, &path, p.text3);
                            if widgets::button(ui, Tone::Primary, None, "Apply").clicked() {
                                planned = Some(apply);
                                ui.close();
                            }
                        }
                        Err(error) => {
                            widgets::paragraph(ui, &error.to_string(), p.danger);
                        }
                    }
                });
            });
            if widgets::button(ui, Tone::Secondary, None, "Break instance")
                .on_hover_text("Makes the parts plain actors under the root; the prefab file stays")
                .clicked()
            {
                match edit::prefab_break(doc, root) {
                    Ok(e) => planned = Some(e),
                    Err(error) => problem = Some(error.to_string()),
                }
            }
        });
    } else {
        let Some(at) = &doc.path else {
            widgets::paragraph(
                ui,
                "Save the level first: prefabs are kept beside it.",
                p.text3,
            );
            return None;
        };
        let id = egui::Id::new("world-prefab-name");
        let mut name: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        let fallback = guids
            .first()
            .and_then(|g| doc.actor(*g))
            .map_or_else(|| "Prefab".to_string(), |a| a.name.clone());
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut name)
                    .hint_text(fallback.as_str())
                    .desired_width(140.0),
            );
            let name = if name.trim().is_empty() {
                fallback.clone()
            } else {
                name.trim().to_string()
            };
            let file = prefab_path(&doc.root, at, &name);
            if widgets::button(ui, Tone::Secondary, None, "Make prefab")
                .on_hover_text(format!(
                    "Saves the selection as {file} and puts one instance in its place"
                ))
                .clicked()
            {
                if doc.peek_prefab(&file).is_ok() {
                    problem = Some(format!("{file} already exists: pick another name"));
                } else {
                    match edit::prefab_create(doc, guids, &file, &name) {
                        Ok(e) => planned = Some(e),
                        Err(error) => problem = Some(error.to_string()),
                    }
                }
            }
        });
        ui.data_mut(|d| d.insert_temp(id, name));
    }
    if let Some(open) = open {
        if let Some(level) = studio.world.level.as_mut() {
            level.open_prefab = open;
        }
    }
    if let Some(problem) = problem {
        studio.toast(problem);
    }
    planned
}

/// Where a new prefab is kept: `world/<world>/prefabs/<name>.prefab.ron` beside the level,
/// relative to the project.
fn prefab_path(root: &std::path::Path, at: &mer_editor_world::LevelPath, name: &str) -> String {
    let mut stem: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    stem = stem.trim_matches('_').to_string();
    if stem.is_empty() {
        stem = "prefab".into();
    }
    let base = at.base.strip_prefix(root).unwrap_or(&at.base);
    let mut parts: Vec<String> = base
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    parts.extend(["world".into(), at.world.clone(), "prefabs".into()]);
    parts.push(format!("{stem}.prefab.ron"));
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::Studio;

    #[test]
    fn prefab_files_go_beside_the_level() {
        let root = std::path::Path::new("/project");
        let at = mer_editor_world::LevelPath::new(root.join("engine/content"), "sample", "main");
        assert_eq!(
            prefab_path(root, &at, " Table Set! "),
            "engine/content/world/sample/prefabs/table_set.prefab.ron"
        );
        assert_eq!(
            prefab_path(
                root,
                &mer_editor_world::LevelPath::new(root, "w", "l"),
                "--"
            ),
            "world/w/prefabs/prefab.prefab.ron"
        );
    }

    /// Making a prefab is one undo step; an instance opens for editing in place, Escape closes
    /// it, and undoing the instance away closes it too.
    #[test]
    fn a_prefab_opens_in_place_and_closes() {
        let ctx = egui::Context::default();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        let mut studio = Studio::new(&ctx, &root);
        studio.page = crate::studio::Page::World;
        let sample = crate::pages::world::levels(&mut studio)
            .into_iter()
            .find(|p| p.world == "sample" && p.level == "main")
            .expect("the sample level");
        crate::pages::world::open_level(&mut studio, sample);
        let frame = |studio: &mut Studio, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1440.0, 900.0),
                )),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| studio.show(ui))
                .textures_delta
                .clear();
        };
        frame(&mut studio, Vec::new());
        let level = studio.world.level.as_ref().expect("open");
        let before = level.doc.snapshot().hash;
        let boxes: Vec<u64> = level
            .doc
            .actors()
            .filter(|a| a.name == "Box A" || a.name == "Box B")
            .map(|a| a.guid)
            .collect();
        let at = level.doc.path.clone().expect("a saved level");
        let file = prefab_path(&level.doc.root, &at, "Two boxes");
        let made = edit::prefab_create(&level.doc, &boxes, &file, "Two boxes").expect("planned");
        let instance = made.select.clone().expect("selects")[0];
        crate::pages::world::apply(&mut studio, Some(&ctx), made);
        let level = studio.world.level.as_mut().expect("open");
        assert_eq!(level.doc.parts_of(instance).len(), 2);
        level.open_prefab = Some(instance);
        frame(&mut studio, Vec::new());
        let level = studio.world.level.as_ref().expect("open");
        assert_eq!(level.open_prefab, Some(instance));
        // The parts pick one by one while it is open.
        let part = level.doc.parts_of(instance)[0].guid;
        assert_eq!(
            mer_editor_world::picking::owner(&level.doc, part, level.open_prefab),
            part
        );
        frame(
            &mut studio,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        frame(&mut studio, Vec::new());
        frame(
            &mut studio,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert_eq!(studio.world.level.as_ref().expect("open").open_prefab, None);
        studio.world.level.as_mut().expect("open").open_prefab = Some(instance);
        frame(
            &mut studio,
            vec![egui::Event::Key {
                key: egui::Key::Z,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
        );
        frame(&mut studio, Vec::new());
        let level = studio.world.level.as_ref().expect("open");
        assert_eq!(
            level.doc.snapshot().hash,
            before,
            "one Ctrl Z takes the prefab back"
        );
        assert_eq!(level.open_prefab, None);
        assert!(level.doc.peek_prefab(&file).is_err());
    }
}
