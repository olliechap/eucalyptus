//! A compact asset list for docked workspaces. Clicking an asset selects it, so the inspector
//! shows its facts; a mesh also opens in the viewport.

use egui::{pos2, Align2, Ui};
use mer_asset_pipeline::AssetKind;
use mer_editor_core::SelectionItem;
use serde_json::json;

use crate::icons::{self, Icon};
use crate::studio::{Command, Studio};
use crate::theme::{self, size};
use crate::widgets;

#[derive(Default)]
pub struct State {
    pub search: String,
}

const MAX_ROWS: usize = 2000;

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    widgets::search_field(
        ui,
        &mut studio.panels.content.search,
        "Find an asset",
        ui.available_width().min(280.0),
    );
    ui.add_space(8.0);
    let query = studio.panels.content.search.trim().to_lowercase();
    let selection = studio.editing.core.selection().clone();
    let matches: Vec<(String, AssetKind, u64)> = studio
        .project
        .assets
        .iter()
        .filter(|asset| query.is_empty() || asset.path.to_lowercase().contains(&query))
        .take(MAX_ROWS)
        .map(|asset| (asset.path.clone(), asset.kind, asset.bytes))
        .collect();
    if matches.is_empty() {
        let hint = if studio.project.assets.is_empty() {
            "Meshes, images, audio and data files under the project appear here once the scan finds them."
        } else {
            "No asset path matches the search."
        };
        widgets::empty_state(ui, Icon::Content, "No assets", hint);
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("dock_content")
        .auto_shrink([false, false])
        .show_rows(ui, 28.0, matches.len(), |ui, range| {
            for (path, kind, bytes) in &matches[range] {
                let item = SelectionItem::asset(path.clone());
                let (rect, response) = widgets::row(ui, 28.0, selection.contains(&item));
                let icon = match kind {
                    AssetKind::Mesh => Icon::Mesh,
                    AssetKind::Image => Icon::Image,
                    AssetKind::Audio => Icon::Audio,
                    AssetKind::Data => Icon::Data,
                };
                icons::paint(
                    ui.painter(),
                    egui::Rect::from_center_size(
                        pos2(rect.left() + 14.0, rect.center().y),
                        egui::Vec2::splat(14.0),
                    ),
                    icon,
                    p.text3,
                );
                widgets::paint_truncated_centered(
                    ui.painter(),
                    pos2(rect.left() + 30.0, rect.center().y),
                    path,
                    theme::body(size::SMALL),
                    p.text,
                    rect.width() - 110.0,
                );
                ui.painter().text(
                    pos2(rect.right() - 8.0, rect.center().y),
                    Align2::RIGHT_CENTER,
                    widgets::bytes(*bytes),
                    theme::body(size::TINY),
                    p.text3,
                );
                // A mesh or a prefab drags into the World view, which places it where it drops.
                let placeable = *kind == AssetKind::Mesh || path.ends_with(".prefab.ron");
                let response = if placeable {
                    let response = response.interact(egui::Sense::click_and_drag());
                    if response.drag_started() {
                        response
                            .dnd_set_drag_payload(crate::pages::world::PlaceAsset(path.clone()));
                    }
                    response.on_hover_text("Drag into the World view to place it")
                } else {
                    response
                };
                if response.clicked() {
                    studio.run(Command::Edit(
                        "selection.set".into(),
                        json!({"items": [item]}),
                    ));
                    if placeable {
                        crate::pages::world::select(studio, path.clone());
                    }
                }
            }
        });
}
