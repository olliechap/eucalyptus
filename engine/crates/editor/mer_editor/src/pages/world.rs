//! World: the scene view. Until levels exist it previews one mesh, so the frame is ready for
//! the outliner, tools and play that the world editor will bring.

use egui::{pos2, vec2, Align2, Frame, Margin, Rect, Sense, Stroke, Ui, UiBuilder, Vec2};
use mer_asset_pipeline::AssetKind;

use crate::icons::{self, Icon};
use crate::shell;
use crate::studio::{Command, Page, Studio};
use crate::theme::{self, size};
use crate::viewport::{load_mesh, LoadedMesh, MeshView, Orbit};
use crate::widgets::{self, Tone};

#[derive(Default)]
pub struct State {
    pub view: MeshView,
    /// The mesh in view, relative to the project root.
    pub path: Option<String>,
    mesh: Option<(String, Result<LoadedMesh, String>)>,
}

impl State {
    fn mesh(&mut self, root: &std::path::Path) -> Option<&LoadedMesh> {
        let path = self.path.clone()?;
        if self.mesh.as_ref().is_none_or(|(loaded, _)| *loaded != path) {
            self.mesh = Some((path.clone(), load_mesh(root, &path)));
        }
        self.mesh.as_ref()?.1.as_ref().ok()
    }
}

const PLAY_LATER: &str =
    "Play needs the game runtime in the studio, which is not built yet. Run the game with cargo for now.";
const TOOLS_LATER: &str = "Moving things needs levels, which arrive with the world editor.";

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let meshes: Vec<String> = studio
        .project
        .assets
        .iter()
        .filter(|asset| asset.kind == AssetKind::Mesh)
        .map(|asset| asset.path.clone())
        .collect();
    if studio.world.path.is_none() {
        studio.world.path = meshes.first().cloned();
    }

    shell::header(
        ui,
        "World",
        "Levels arrive with the world editor. Until then, preview any mesh in the project.",
        |ui| {
            shell::soon(ui, Tone::Primary, Some(Icon::Play), "Play", PLAY_LATER);
            shell::soon(ui, Tone::Secondary, Some(Icon::Plus), "Add", TOOLS_LATER);
            ui.add_space(6.0);
            ui.add_enabled_ui(false, |ui| {
                for (icon, name) in [
                    (Icon::Scale, "Scale (R)"),
                    (Icon::Refresh, "Rotate (E)"),
                    (Icon::Move, "Move (W)"),
                ] {
                    widgets::icon_button(ui, icon, &format!("{name}. {TOOLS_LATER}"));
                }
            });
            widgets::icon_button(ui, Icon::Cursor, "Select (Q)");
        },
    );

    let body = ui.available_rect_before_wrap();
    let outliner = Rect::from_min_max(body.min, pos2(body.left() + 232.0, body.bottom()));
    let view = Rect::from_min_max(pos2(outliner.right(), body.top()), body.max)
        .shrink2(vec2(12.0, 0.0))
        .with_max_y(body.bottom() - 12.0);

    let mut child = ui.new_child(UiBuilder::new().max_rect(outliner.shrink2(vec2(16.0, 0.0))));
    outline(&mut child, studio, &meshes);

    let root = studio.root().clone();
    let state = &mut studio.world;
    let mesh = state.mesh(&root).cloned();
    let error = state
        .mesh
        .as_ref()
        .and_then(|(_, result)| result.as_ref().err().cloned());
    let rounded = Frame::new()
        .corner_radius(14)
        .stroke(Stroke::new(1.0, p.border))
        .inner_margin(Margin::ZERO);
    let mut view_ui = ui.new_child(UiBuilder::new().max_rect(view));
    rounded.show(&mut view_ui, |ui| {
        let inner = ui.available_rect_before_wrap();
        let response = state.view.show(ui, inner, mesh.as_ref(), &p);
        let painter = ui.painter_at(inner);
        let chip = |at: egui::Pos2, text: &str| {
            let galley = painter.layout_no_wrap(text.to_string(), theme::body(size::TINY), p.text2);
            let rect = Rect::from_min_size(at, galley.size() + vec2(16.0, 8.0));
            painter.rect_filled(rect, 255, p.surface.gamma_multiply(0.85));
            painter.galley(rect.min + vec2(8.0, 4.0), galley, p.text2);
            rect.right() + 6.0
        };
        let x = chip(inner.min + vec2(12.0, 12.0), "Perspective");
        chip(pos2(x, inner.top() + 12.0), "CPU preview");
        painter.text(
            inner.center_bottom() + vec2(0.0, -16.0),
            Align2::CENTER_BOTTOM,
            "Drag to orbit · scroll to zoom · double-click to reset",
            theme::body(size::TINY),
            p.text3,
        );
        if let Some(error) = &error {
            painter.text(
                inner.center(),
                Align2::CENTER_CENTER,
                format!("This mesh did not load: {error}"),
                theme::body(size::SMALL),
                p.danger,
            );
        } else if mesh.is_none() {
            painter.text(
                inner.center(),
                Align2::CENTER_CENTER,
                "No meshes in this project yet",
                theme::body(size::BODY),
                p.text3,
            );
        }
        response.on_hover_cursor(egui::CursorIcon::Grab);
    });
    ui.allocate_rect(body, Sense::hover());
}

fn outline(ui: &mut Ui, studio: &mut Studio, meshes: &[String]) {
    let p = studio.palette;
    ui.spacing_mut().item_spacing.y = 2.0;
    widgets::section(ui, "LEVEL");
    ui.add_space(2.0);
    widgets::paragraph(
        ui,
        "No level yet. The outliner fills in when levels exist.",
        p.text3,
    );
    ui.add_space(16.0);
    widgets::section(ui, "PREVIEW A MESH");
    ui.add_space(2.0);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for path in meshes {
                let selected = studio.world.path.as_deref() == Some(path);
                let (rect, response) = widgets::row(ui, 30.0, selected);
                icons::paint(
                    ui.painter(),
                    Rect::from_center_size(
                        pos2(rect.left() + 16.0, rect.center().y),
                        Vec2::splat(15.0),
                    ),
                    Icon::Mesh,
                    if selected { p.accent } else { p.text2 },
                );
                let name = path.rsplit('/').next().unwrap_or(path);
                ui.painter().text(
                    pos2(rect.left() + 32.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    name,
                    theme::body(size::SMALL + 0.5),
                    if selected { p.text } else { p.text2 },
                );
                if response.on_hover_text(path).clicked() {
                    studio.world.path = Some(path.clone());
                    studio.world.view.orbit = Orbit::default();
                }
            }
            if meshes.is_empty() {
                widgets::paragraph(ui, "Add a .gltf file to see it here.", p.text3);
            }
        });
}

/// The inspector for what is in view.
pub fn detail(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let root = studio.root().clone();
    let mesh = studio.world.mesh(&root).cloned();
    let Some(mesh) = mesh else {
        crate::pages::detail_header(ui, "Inspector", "Nothing selected");
        return;
    };
    let name = if mesh.name.is_empty() {
        mesh.path
            .rsplit('/')
            .next()
            .unwrap_or(&mesh.path)
            .to_string()
    } else {
        mesh.name.clone()
    };
    ui.horizontal(|ui| {
        widgets::strong(ui, "Inspector", size::HEADING + 2.0);
    });
    widgets::text(ui, &name, size::SMALL, p.text3);
    ui.add_space(14.0);

    widgets::section(ui, "TRANSFORM");
    ui.add_space(2.0);
    for (label, value) in [("Position", "0.0"), ("Rotation", "0.0"), ("Scale", "1.0")] {
        ui.horizontal(|ui| {
            widgets::cell(ui, label, 72.0, theme::body(size::SMALL), p.text2);
            for _ in 0..3 {
                widgets::value_box(ui, value, 58.0).on_hover_text(TOOLS_LATER);
            }
        });
    }
    ui.add_space(14.0);

    widgets::section(ui, "MESH");
    ui.add_space(2.0);
    widgets::fact(ui, "File", &mesh.path);
    widgets::fact(ui, "Vertices", &mesh.vertices.to_string());
    widgets::fact(ui, "Triangles", &mesh.triangles.to_string());
    if let Some((min, max)) = mesh.bounds {
        widgets::fact(
            ui,
            "Size",
            &format!(
                "{:.2} × {:.2} × {:.2}",
                max[0] - min[0],
                max[1] - min[1],
                max[2] - min[2]
            ),
        );
    }
    ui.add_space(14.0);

    widgets::section(ui, "CAMERA");
    ui.add_space(2.0);
    let camera = studio.world.view.orbit.camera();
    let offset = camera.eye - camera.target;
    let ground = (offset.x * offset.x + offset.z * offset.z).sqrt();
    let yaw = offset.x.atan2(offset.z).to_degrees().rem_euclid(360.0);
    let pitch = offset.y.atan2(ground).to_degrees();
    widgets::fact(ui, "Yaw", &format!("{yaw:.0}°"));
    widgets::fact(ui, "Pitch", &format!("{pitch:.0}°"));
    widgets::fact(ui, "Distance", &format!("{:.2}", offset.length()));
    ui.add_space(16.0);

    ui.horizontal_wrapped(|ui| {
        if widgets::button(ui, Tone::Secondary, Some(Icon::Content), "Open in Content").clicked() {
            studio.run(Command::OpenAsset(mesh.path.clone()));
        }
        if widgets::button(ui, Tone::Ghost, Some(Icon::Agents), "Ask for a change").clicked() {
            studio.home.draft = format!("In {}: ", mesh.path);
            studio.home.focus = true;
            studio.run(Command::Go(Page::Home));
        }
    });
}
